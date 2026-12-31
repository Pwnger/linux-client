//! What is hidden in a letter, the attachments of a chat, lists with ticks, pinned letters and stickers.

use std::path::Path;

use msgr_core::client::{Client, ClientError};
use msgr_core::media::{MAX_PICTURE, read_most};
use msgr_core::model::{Body, Checklist, Message, Ticked};
use msgr_core::sets::Pack;
use msgr_stickers::{Shelf, Source, matching, shelves};
use msgr_words::{fill, tr};

use crate::{BoxError, Shown, attachment, gist, in_place, letter, painted, plain};

pub const COMMANDS: [&str; 11] = [
    "/show",
    "/media",
    "/todo",
    "/tick",
    "/untick",
    "/pin-message",
    "/unpin-message",
    "/pinned",
    "/stickers",
    "/sticker",
    "/set",
];

fn number(text: &str) -> Result<usize, ClientError> {
    text.trim().parse().map_err(|_| ClientError::BadInput)
}

/// What a person counts from one.
fn place(text: &str) -> Result<usize, ClientError> {
    number(text)?.checked_sub(1).ok_or(ClientError::BadInput)
}

/// A list with how many have ticked each point, and with their names where there is room for them.
pub fn list(list: &Checklist, ticks: &[Ticked], names: bool) -> String {
    let title = Some(&list.title).filter(|title| !title.is_empty());
    let title = title.map_or(String::new(), |title| format!(" «{}»", plain(title)));
    let mut out = format!("[{}{title}]", tr("list"));
    for (at, point) in list.points.iter().enumerate() {
        let who: Vec<_> = ticks.iter().filter(|t| t.marks >> at & 1 != 0).collect();
        let count = if who.is_empty() { " ".into() } else { who.len().to_string() };
        out += &format!("\n    {}. [{count}] {}", at + 1, plain(point));
        if names && !who.is_empty() {
            let name = |t: &&Ticked| match &t.name {
                _ if t.mine => tr("you").to_owned(),
                name if name.is_empty() => "?".into(),
                name => plain(name),
            };
            out += &format!(": {}", who.iter().map(name).collect::<Vec<_>>().join(", "));
        }
    }
    out
}

/// The ticks of a list in one line, to tell when they change: the point and how many people.
pub fn ticked(ticks: &[Ticked]) -> Option<String> {
    let count = |at: u32| ticks.iter().filter(|t| t.marks >> at & 1 != 0).count();
    let points = (0..u32::BITS).map(|at| (at + 1, count(at))).filter(|(_, count)| *count > 0);
    let points: Vec<_> = points.map(|(at, count)| format!("{at}×{count}")).collect();
    (!points.is_empty()).then(|| format!("☑ {}", points.join(" ")))
}

fn one(client: &Client, chat: u32, seq: u64) -> Result<Message, BoxError> {
    Ok(client.letters(chat, [seq])?.pop().ok_or(ClientError::NotFound)?)
}

/// The list that is meant: the `back`th letter from the end, or the last one that is a list.
fn which(client: &Client, shown: &Shown, chat: u32, back: &str) -> Result<u64, BoxError> {
    if !back.is_empty() {
        return letter(client, shown, chat, Some(number(back)?));
    }
    let lists = client.messages(chat, 1000)?.into_iter().rev();
    let last = lists.filter(|m| matches!(m.body, Body::List(_))).map(|m| m.seq).next();
    Ok(last.ok_or(ClientError::NotFound)?)
}

/// The set number `text` of those that `/stickers` prints.
fn shelf(client: &Client, text: &str) -> Result<Shelf, BoxError> {
    let at = place(text)?;
    Ok(shelves(client)?.into_iter().nth(at).ok_or(ClientError::NotFound)?)
}

/// Only what the person has added is a file.
fn kept(client: &Client, text: &str) -> Result<u64, BoxError> {
    match shelf(client, text)?.source {
        Source::Kept(id) => Ok(id),
        Source::Ours(_) => Err(ClientError::BadInput.into()),
    }
}

pub fn command(
    client: &Client,
    shown: &Shown,
    word: &str,
    rest: &str,
    chosen: impl Fn() -> Result<u32, BoxError>,
) -> Result<(), BoxError> {
    let (first, tail) = rest.split_once(' ').map_or((rest, ""), |(a, b)| (a, b.trim()));
    match word {
        "/show" => {
            let chat = chosen()?;
            let m = one(client, chat, letter(client, shown, chat, Some(number(rest)?))?)?;
            match &m.body {
                Body::Text(text) => println!("{}", painted(text, false, true)),
                Body::List(all) => println!("{}", list(all, &m.ticks, true)),
                _ => return Err(ClientError::BadInput.into()),
            }
        }
        "/media" => {
            let all = client.gallery(chosen()?)?;
            if all.is_empty() {
                println!("{}", tr("nothing found"));
            }
            for m in all {
                if let Body::Media { kind, blob, size, name, once, .. } = m.body {
                    println!("{}", attachment(kind, blob, size, &name, once, m.outgoing));
                }
            }
        }
        "/todo" => {
            let (title, points) = rest.split_once(": ").unwrap_or(("", rest));
            let points = points.split(';').map(str::to_owned).collect();
            client.send_list(chosen()?, None, &Checklist { title: title.into(), points })?;
        }
        "/tick" | "/untick" => {
            let chat = chosen()?;
            let seq = which(client, shown, chat, tail)?;
            client.tick(chat, seq, place(first)?, word == "/tick")?;
        }
        "/pin-message" => {
            let chat = chosen()?;
            client.pin_letter(chat, letter(client, shown, chat, Some(number(rest)?))?, true)?;
        }
        "/unpin-message" => {
            let chat = chosen()?;
            let all = client.pinned(chat)?;
            let m = all.get(place(rest)?).ok_or(ClientError::NotFound)?;
            client.pin_letter(chat, m.seq, false)?;
        }
        "/pinned" => {
            let all = client.pinned(chosen()?)?;
            if all.is_empty() {
                println!("{}", tr("nothing found"));
            }
            for (at, m) in all.iter().enumerate() {
                println!("{}. {}", at + 1, gist(&m.body));
            }
        }
        "/stickers" => stickers(&shelves(client)?, rest)?,
        "/sticker" => {
            let chat = chosen()?;
            if let (Ok(set), Ok(at)) = (number(first), place(tail)) {
                let source = shelf(client, &set.to_string())?.source;
                return Ok(msgr_stickers::send(client, chat, None, source, at)?);
            }
            let raw = read_most(Path::new(rest), MAX_PICTURE)?;
            let (file, shape) = msgr_pack::prepare(&raw).map_err(ClientError::from)?;
            client.answer_media(chat, None, file, shape.into(), false)?;
        }
        "/set" => set(client, shown, first, tail, chosen)?,
        _ => return Err(ClientError::BadInput.into()),
    }
    Ok(())
}

/// All of them set by set, or those that go with an emoji. The numbers are for `/sticker`.
fn stickers(all: &[Shelf], emoji: &str) -> Result<(), ClientError> {
    let found = matching(all, emoji);
    if !emoji.is_empty() && found.is_empty() {
        return Err(ClientError::NotFound);
    }
    for (at, shelf) in all.iter().enumerate() {
        let one = |(at, sticker): (usize, &msgr_pack::Sticker)| {
            let fits = emoji.is_empty() || found.contains(&(shelf.source, at));
            fits.then(|| format!("{} {} {}", at + 1, sticker.word, sticker.emoji.join("")))
        };
        let words: Vec<_> = shelf.stickers.iter().enumerate().filter_map(one).collect();
        if !words.is_empty() {
            let name = shelf.full.as_ref().unwrap_or(&shelf.name);
            println!("{} {name}: {}", at + 1, words.join(", "));
        }
    }
    if emoji.is_empty() {
        println!("{} {}", tr("Create a set in the browser:"), msgr_stickers::MAKER);
    }
    Ok(())
}

/// A set is known by the digits in its full name, so that is what is printed.
fn set(
    client: &Client,
    shown: &Shown,
    what: &str,
    rest: &str,
    chosen: impl Fn() -> Result<u32, BoxError>,
) -> Result<(), BoxError> {
    match what {
        "add" => {
            let pack = match number(rest) {
                Ok(back) => {
                    let chat = chosen()?;
                    client.set_in(chat, letter(client, shown, chat, Some(back))?)?
                }
                Err(_) => Pack::at(Path::new(rest))?,
            };
            client.add_set(&pack)?;
            println!("* {}", fill(tr("the set is added: {name}"), &[("name", &pack.full)]));
        }
        "send" => client.send_set(chosen()?, None, &client.set(kept(client, rest)?)?)?,
        "save" => {
            let (at, to) = rest.split_once(' ').ok_or(ClientError::BadInput)?;
            let pack = client.set(kept(client, at)?)?;
            in_place(Path::new(to), |path| client.save_made(pack.file().1, path))?;
        }
        "remove" => client.remove_set(kept(client, rest)?)?,
        _ => return Err(ClientError::BadInput.into()),
    }
    Ok(())
}
