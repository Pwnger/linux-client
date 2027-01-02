//! Letters in other languages are translated on this computer.

use std::io::IsTerminal;

use msgr_core::client::{Client, ClientError};
use msgr_core::model::{Body, Message};
use msgr_core::tongues::MIDDLE;
use msgr_words::{fill, tongues::tongue, tr};

use crate::{BoxError, Shown, gist, letter, megabytes, painted};

/// The name in the language of the program, or the English one.
fn called(code: &str, name: &str) -> String {
    let known = tongue(code);
    if known.is_empty() { name.into() } else { known.into() }
}

fn named(client: &Client, code: &str) -> String {
    let all = client.languages();
    called(code, all.iter().find(|one| one.code == code).map_or(code, |one| &one.name))
}

/// Without a language to translate into nothing else can be done: it is chosen first.
fn choose(client: &Client) {
    println!("{}", tr("choose the language to translate into: /language my <code>"));
    let near = client.near_tongues();
    let near = near.iter().map(|code| format!("{code} {}", named(client, code)));
    let near = near.collect::<Vec<_>>().join(", ");
    let words = tr("perhaps you understand one of these: {languages}");
    println!("{}", fill(words, &[("languages", &near)]));
}

/// What is here and what can be had.
pub fn list(client: &Client) -> Result<(), BoxError> {
    let (own, here) = client.tongues()?;
    match &own {
        Some(own) => {
            let words = tr("messages are translated into: {language}");
            println!("{}", fill(words, &[("language", &named(client, own))]));
        }
        None => choose(client),
    }
    for one in &here {
        let (size, got) =
            (megabytes(one.size.into()), 100 * u64::from(one.got) / u64::from(one.size.max(1)));
        let state = if one.ready { size } else { format!("{got} %, {size}") };
        let name = called(&one.code, &one.name);
        if one.own {
            println!("  {MIDDLE} {} ({name}): {state}", tr("general package"));
        } else {
            println!("  {} {name}: {state}", one.code);
        }
    }
    if let Some(trouble) = client.tongue_trouble() {
        println!("! {}", tr(trouble.text()));
    }
    let all = client.languages().into_iter().filter(|one| one.code != MIDDLE);
    let all = all.map(|one| format!("{} {}", one.code, called(&one.code, &one.name)));
    println!(
        "{}",
        fill(tr("languages: {languages}"), &[("languages", &all.collect::<Vec<_>>().join(", "))])
    );
    Ok(())
}

/// `my <code>`, `add <code>`, `drop <code>`; whatever has to be downloaded is asked about first.
pub fn language(client: &Client, rest: &str) -> Result<(), BoxError> {
    let mut words = rest.split_whitespace();
    let (Some(what), Some(code), agreed, None) =
        (words.next(), words.next(), words.next(), words.next())
    else {
        return Err(ClientError::BadInput.into());
    };
    if agreed.is_some_and(|word| !["tor", "direct"].contains(&word)) {
        return Err(ClientError::BadInput.into());
    }
    let direct = agreed == Some("direct");
    let offers = client.languages();
    let offer = |code: &str| offers.iter().find(|one| one.code == code);
    let asked = offer(code).ok_or(ClientError::NotFound)?;
    let (own, here) = client.tongues()?;
    let general = here.iter().any(|one| one.own);
    let into = |code: &str| offer(code).and_then(|one| one.own).ok_or(ClientError::NotFound);
    // `true` when it has to be agreed to first.
    let asks = |name: &str, size: u32| {
        if agreed.is_some() {
            return false;
        }
        let words = tr(
            "{language}, {size}, will be downloaded from our page on Hugging Face: the translation models of Mozilla, the makers of Firefox.\n  {tor}   through Tor: the site sees that somebody takes this language, and not who\n  {direct}   directly: usually faster and works without Tor, but the site sees your internet address, and your provider sees that you turn to this site",
        );
        let command = |way: &str| format!("/language {what} {} {way}", asked.code);
        let (size, tor, direct) = (megabytes(size.into()), command("tor"), command("direct"));
        let about = [("language", name), ("size", &size), ("tor", &tor), ("direct", &direct)];
        println!("{}", fill(words, &about));
        true
    };
    let name = called(code, &asked.name);
    // What is written in the own language needs no translation, but it may still be coming from before it was chosen.
    let coming = here.iter().any(|one| !one.own && one.code == code);
    let code = if what == "add" && own.as_deref() == Some(code) && !coming { MIDDLE } else { code };
    match what {
        "my" if general && own.as_deref() == Some(code) && agreed.is_none() => {}
        "my" => {
            let size = into(code)?;
            // Whoever had the general package wants the one into the new language too.
            if !general {
                client.set_tongue(code, None)?;
            } else if !asks(&name, size) {
                client.set_tongue(code, Some(direct))?;
            }
        }
        // It is here or comes already, and goes on the way that was chosen.
        "add"
            if agreed.is_none()
                && here.iter().any(|one| {
                    if code == MIDDLE { one.own } else { !one.own && one.code == code }
                }) => {}
        "add" => {
            let Some(own) = own else {
                choose(client);
                return Ok(());
            };
            let package = if general && code != MIDDLE { 0 } else { into(&own)? };
            let along = tr("general package");
            let name = match (code, package) {
                (MIDDLE, _) => along.to_owned(),
                (_, 0) => name,
                _ => format!("{name} + {along}"),
            };
            let read = if code == MIDDLE { None } else { asked.read };
            if !asks(&name, read.unwrap_or_default() + package) {
                client.take_tongue(code, direct)?;
            }
        }
        "drop"
            if here
                .iter()
                .any(|one| if code == MIDDLE { one.own } else { !one.own && one.code == code }) =>
        {
            client.remove_tongue(code)?;
        }
        "drop" => return Err(ClientError::NotFound.into()),
        _ => return Err(ClientError::BadInput.into()),
    }
    Ok(())
}

/// A language that is missing, and the command that brings it.
fn lacks(client: &Client, code: &str) {
    if client.tongues().is_ok_and(|(own, _)| own.is_none()) {
        return choose(client);
    }
    let name = if code == MIDDLE { tr("general package").to_owned() } else { named(client, code) };
    let words = tr("not downloaded yet: {language}. Get it: /language add {code}");
    println!("{}", fill(words, &[("language", &name), ("code", code)]));
}

/// The translation under the gist of what it is made of.
pub fn line(m: &Message) -> Option<String> {
    let text = painted(m.translated()?, std::io::stdout().is_terminal(), false);
    Some(format!("  ⇄ {text} ← «{}»", gist(&m.body)))
}

/// Of the open chat all that comes, or one letter by hand.
pub fn translate(
    client: &Client,
    shown: &mut Shown,
    chat: u32,
    rest: &str,
) -> Result<(), BoxError> {
    if let Ok(back) = rest.parse() {
        let seq = letter(client, shown, chat, Some(back))?;
        let m = client.letters(chat, [seq])?.pop().ok_or(ClientError::NotFound)?;
        if m.outgoing || !matches!(m.body, Body::Text(_)) {
            return Err(ClientError::BadInput.into());
        }
        if let Some(missing) = client.translate(chat, seq)? {
            lacks(client, &missing);
            return Ok(());
        }
        // Here, and not when the news comes: it may stand further up than the chat is read then.
        for m in client.letters(chat, [seq])? {
            if let (Some(line), Some(made)) = (line(&m), &m.translation) {
                shown.turned.insert((chat, seq), made.to.clone());
                println!("{line}");
            }
        }
        return Ok(());
    }
    match rest {
        "" => {}
        "on" | "off" => client.set_chat_tongue(chat, rest == "on")?,
        _ => return Err(ClientError::BadInput.into()),
    }
    let Some(heard) = client.chat_tongue(chat)? else {
        println!("{}", tr("messages of this chat are translated only by hand: /translate <N>"));
        return Ok(());
    };
    let words = match heard.language {
        Some(code) => fill(
            tr("translated by themselves: the last 20 messages and all new ones, from: {language}"),
            &[("language", &named(client, &code))],
        ),
        None => tr("translated by themselves: the last 20 messages and all new ones").into(),
    };
    println!("{words}");
    heard.missing.iter().for_each(|code| lacks(client, code));
    Ok(())
}
