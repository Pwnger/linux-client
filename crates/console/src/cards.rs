//! What is hidden in a letter, the attachments of a chat, lists with ticks, pinned letters and stickers.

use std::path::Path;

use msgr_core::client::{Client, ClientError};
use msgr_core::content::POINT;
use msgr_core::media::{MAX_PICTURE, read_most};
use msgr_core::model::{Body, Checklist, Ticked};
use msgr_core::sets::Pack;
use msgr_stickers::{Shelf, Source, matching, shelves};
use msgr_words::{fill, tr};

use crate::{BoxError, Shown, attachment, gist, letter, painted, plain, save, sending};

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

/// The list that is meant: the `back`th letter from the end, or the list printed last. One that came late stands last on
/// the screen and not in the chat.
fn which(client: &Client, shown: &Shown, chat: u32, back: &str) -> Result<u64, BoxError> {
    if !back.is_empty() {
        return letter(client, shown, chat, Some(number(back)?));
    }
    for (_, seq) in shown.lists.borrow().iter().rev().filter(|(of, _)| *of == chat) {
        if client.is_here(chat, *seq)? {
            return Ok(*seq);
        }
    }
    Err(ClientError::NotFound.into())
}

/// The single stickers are called by a word: the numbers of the sets stay the same when the first one is kept.
const MINE: &str = "my";

/// All sets. Each keeps its number while the program runs: a new one comes last, a removed one leaves its place empty.
fn sets(client: &Client, shown: &Shown) -> Result<Vec<Shelf>, BoxError> {
    let all = shelves(client)?;
    let mut numbers = shown.sets.borrow_mut();
    for shelf in all.iter().filter(|shelf| shelf.source != Source::Mine) {
        if !numbers.contains(&shelf.source) {
            numbers.push(shelf.source);
        }
    }
    Ok(all)
}

/// The set number `text` of those that `/stickers` prints.
fn shelf(client: &Client, shown: &Shown, text: &str) -> Result<Shelf, BoxError> {
    let all = shelves(client)?;
    let source = if text == MINE {
        Some(Source::Mine)
    } else {
        let mut numbers = shown.sets.borrow_mut();
        if numbers.is_empty() {
            // Those that come with the program are the same everywhere. The number of any other has to be seen first.
            let ours = all.iter().map(|shelf| shelf.source);
            numbers.extend(ours.filter(|source| matches!(source, Source::Ours(_))));
        }
        numbers.get(place(text)?).copied()
    };
    let found = all.into_iter().find(|shelf| Some(shelf.source) == source);
    Ok(found.ok_or(ClientError::NotFound)?)
}

/// The sticker number `text` of the set `set`.
fn sticker(
    client: &Client,
    shown: &Shown,
    set: &str,
    text: &str,
) -> Result<(Source, u64), BoxError> {
    let shelf = shelf(client, shown, set)?;
    let found = if shelf.source == Source::Mine {
        // Each has a number of its own: what is left keeps it when another one is dropped.
        let own = number(text)? as u64;
        shelf.stickers.iter().find(|(number, _)| *number == own)
    } else {
        shelf.stickers.get(place(text)?)
    };
    Ok((shelf.source, found.ok_or(ClientError::NotFound)?.0))
}

/// Only what the person has added is a file.
fn kept(client: &Client, shown: &Shown, text: &str) -> Result<u64, BoxError> {
    match shelf(client, shown, text)?.source {
        Source::Kept(id) => Ok(id),
        Source::Ours(_) | Source::Mine => Err(ClientError::BadInput.into()),
    }
}

pub fn command(
    client: &Client,
    shown: &Shown,
    word: &str,
    rest: &str,
    chosen: impl Fn() -> Result<u32, BoxError>,
) -> Result<(), BoxError> {
    let (first, tail) =
        rest.split_once(char::is_whitespace).map_or((rest, ""), |(a, b)| (a, b.trim()));
    match word {
        "/show" => {
            let chat = chosen()?;
            let seq = letter(client, shown, chat, Some(number(rest)?))?;
            let m = client.letters(chat, [seq])?.pop().ok_or(ClientError::NotFound)?;
            match &m.body {
                // At the edge it would look like a notice of ours or like somebody else speaking.
                Body::Text(text) => {
                    println!("  ▒ {}", painted(text, false, true));
                    if let Some(text) = m.translated() {
                        println!("  ⇄ {}", painted(text, false, true));
                    }
                }
                Body::List(all) => {
                    println!("{}", list(all, &m.ticks, true));
                    // Its points are the ones before the eyes now.
                    shown.lists.borrow_mut().push((chat, seq));
                }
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
            // A colon after the first point belongs to a point.
            let titled = rest.split_once(": ").filter(|(title, _)| !title.contains(';'));
            let (title, points) = titled.unwrap_or(("", rest));
            let points = points.split(';').map(str::to_owned).collect();
            let list = Checklist { title: title.into(), points };
            // The core would cut them short without a word.
            let long = |text: &String| text.trim().chars().count() > POINT;
            if long(&list.title) || list.points.iter().any(long) {
                return Err(ClientError::TooLarge.into());
            }
            let chat = chosen()?;
            // The one begun in the window is another list.
            client.send_other_list(chat, &list)?;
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
            // By the numbers that were printed: somebody may have pinned or unpinned another one since.
            let all = shown.pins.borrow().get(&chat).cloned().ok_or(ClientError::NotFound)?;
            client.pin_letter(chat, *all.get(place(rest)?).ok_or(ClientError::NotFound)?, false)?;
        }
        "/pinned" => {
            let chat = chosen()?;
            let all = client.pinned(chat)?;
            shown.pins.borrow_mut().insert(chat, all.iter().map(|m| m.seq).collect());
            if all.is_empty() {
                println!("{}", tr("nothing found"));
            }
            for (at, m) in all.iter().enumerate() {
                println!("{}. {}", at + 1, gist(&m.body));
            }
        }
        "/stickers" => stickers(&sets(client, shown)?, &shown.sets.borrow(), rest)?,
        "/sticker" => {
            let numbered = number(tail).is_ok();
            if numbered && first == "drop" {
                let (_, id) = sticker(client, shown, MINE, tail)?;
                return Ok(client.remove_my_sticker(id)?);
            }
            let chat = chosen()?;
            if numbered && first == "keep" {
                let seq = letter(client, shown, chat, Some(number(tail)?))?;
                client.add_sticker(chat, seq)?;
                println!("* {}", tr("the sticker is among yours: /stickers"));
                return Ok(());
            }
            if numbered && (first == MINE || number(first).is_ok()) {
                let (source, at) = sticker(client, shown, first, tail)?;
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
fn stickers(all: &[Shelf], numbers: &[Source], emoji: &str) -> Result<(), ClientError> {
    let found = matching(all, emoji);
    if !emoji.is_empty() && found.is_empty() {
        return Err(ClientError::NotFound);
    }
    for shelf in all {
        let one = |(at, (number, sticker)): (usize, &(u64, msgr_pack::Sticker))| {
            let fits = found.iter().any(|(of, n, _)| (of, n) == (&shelf.source, number));
            let shown = if shelf.source == Source::Mine { *number } else { at as u64 + 1 };
            let word = format!("{shown} {} {}", sticker.word, sticker.emoji.join(""));
            (emoji.is_empty() || fits).then(|| word.trim_end().to_owned())
        };
        let words: Vec<_> = shelf.stickers.iter().enumerate().filter_map(one).collect();
        let (number, name) = if shelf.source == Source::Mine {
            (MINE.to_owned(), tr("your own"))
        } else {
            let at = numbers.iter().position(|source| *source == shelf.source).unwrap_or_default();
            ((at + 1).to_string(), shelf.full.as_deref().unwrap_or(&shelf.name))
        };
        if !words.is_empty() {
            println!("{number} {name}: {}", words.join(", "));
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
        "send" => {
            let (chat, pack) = (chosen()?, client.set(kept(client, shown, rest)?)?);
            let size = pack.file().1.len() as u64;
            sending(client, chat, size, || client.send_set(chat, None, &pack))?;
        }
        "save" => {
            let (at, to) = rest.split_once(char::is_whitespace).ok_or(ClientError::BadInput)?;
            let pack = client.set(kept(client, shown, at)?)?;
            save(client, Path::new(to), |path| client.save_made(pack.file().1, path))?;
        }
        "remove" => client.remove_set(kept(client, shown, rest)?)?,
        _ => return Err(ClientError::BadInput.into()),
    }
    Ok(())
}
