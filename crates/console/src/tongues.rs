//! Letters in other languages are translated on this computer.

use msgr_core::client::{Client, ClientError};
use msgr_words::{fill, tongues::tongue, tr};

use crate::{BoxError, Shown, letter, megabytes};

/// The name in the language of the program, or the English one.
fn called(code: &str, name: &str) -> String {
    let known = tongue(code);
    if known.is_empty() { name.into() } else { known.into() }
}

/// What is here and what can be had.
pub fn list(client: &Client) -> Result<(), BoxError> {
    let (own, here) = client.tongues()?;
    match &own {
        Some(own) => {
            let words = tr("messages are translated into: {language}");
            println!("{}", fill(words, &[("language", &called(own, own))]));
        }
        None => println!("{}", tr("choose your language: /language my <code>")),
    }
    for one in &here {
        let (size, got) =
            (megabytes(one.size.into()), 100 * u64::from(one.got) / u64::from(one.size.max(1)));
        let state = if one.ready { size } else { format!("{got} %, {size}") };
        println!("  {} {}: {state}", one.code, called(&one.code, &one.name));
    }
    if let Some(trouble) = client.tongue_trouble() {
        println!("! {}", tr(trouble.text()));
    }
    let all = client
        .languages()
        .into_iter()
        .map(|one| format!("{} {}", one.code, called(&one.code, &one.name)));
    println!(
        "{}",
        fill(tr("languages: {languages}"), &[("languages", &all.collect::<Vec<_>>().join(", "))])
    );
    Ok(())
}

/// `my <code>|off`, `add <code>`, `drop <code>`; whatever has to be downloaded is asked about first.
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
    let offer = || offers.iter().find(|one| one.code == code).ok_or(ClientError::NotFound);
    // `true` when it has to be agreed to first.
    let asks = |size: Option<u32>, here: bool| -> Result<bool, ClientError> {
        let name = called(code, &offer()?.name);
        let size = size.ok_or(ClientError::NotFound)?;
        if size == 0 || here || agreed.is_some() {
            return Ok(false);
        }
        let words = tr(
            "{language}, {size}, will be downloaded from our page on Hugging Face: the translation models of Mozilla, the makers of Firefox.\n  {tor}   through Tor: the site sees that somebody takes this language, and not who\n  {direct}   directly: usually faster and works without Tor, but the site sees your internet address, and your provider sees that you turn to this site",
        );
        let command = |way: &str| format!("/language {what} {code} {way}");
        let (size, tor, direct) = (megabytes(size.into()), command("tor"), command("direct"));
        let about = [("language", &*name), ("size", &size), ("tor", &tor), ("direct", &direct)];
        println!("{}", fill(words, &about));
        Ok(true)
    };
    let (own, here) = client.tongues()?;
    match what {
        "my" if code == "off" => client.set_tongue(None, false)?,
        "my" => {
            if !asks(offer()?.own, own.as_deref() == Some(code))? {
                client.set_tongue(Some(code), direct)?;
            }
        }
        "add" => {
            if !asks(offer()?.read, here.iter().any(|one| !one.own && one.code == code))? {
                client.add_tongue(code, direct)?;
            }
        }
        "drop" => client.remove_tongue(code)?,
        _ => return Err(ClientError::BadInput.into()),
    }
    Ok(())
}

/// The language of the open chat, or one letter by hand.
pub fn translate(
    client: &Client,
    shown: &mut Shown,
    chat: u32,
    rest: &str,
) -> Result<(), BoxError> {
    if let Ok(back) = rest.parse() {
        let seq = letter(client, shown, chat, Some(back))?;
        // Asked for, it is printed once more.
        shown.turned.remove(&(chat, seq));
        return Ok(client.translate(chat, seq)?);
    }
    match rest {
        "" => {}
        "off" => client.set_chat_tongue(chat, None)?,
        code if client.readable()?.iter().any(|one| one.code == code) => {
            client.set_chat_tongue(chat, Some(code))?
        }
        _ => return Err(ClientError::NoLanguage.into()),
    }
    match client.chat_tongue(chat)? {
        Some(code) => {
            let words = tr(
                "translated by themselves: the last 20 messages and all new ones, from: {language}",
            );
            println!("{}", fill(words, &[("language", &called(&code, &code))]));
        }
        None => {
            println!("{}", tr("messages of this chat are translated only by hand: /translate <N>"))
        }
    }
    Ok(())
}
