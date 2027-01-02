//! Stories, who is shown them, and what a person says about themselves.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use msgr_core::client::{Client, ClientError, clean_name};
use msgr_core::content::{MessageId, is_emoji};
use msgr_core::media::{MAX_PICTURE, prepare_photo, read_most};
use msgr_core::model::{Face, List};
use msgr_core::stories::Loaded;
use msgr_words::{fill, tr};

use crate::{BoxError, go_on, is_gone, name, plain, save, sort};

/// What stood under a number when `/stories` was printed last.
pub enum Listed {
    Mine(u64),
    Theirs(u32, MessageId),
}

#[derive(Default)]
pub struct Stories {
    pub listed: Vec<Listed>,
    /// Those that are no news any more.
    known: HashSet<(u32, MessageId)>,
    /// Those the person is waiting for, and where to put them.
    wanted: Vec<(u32, MessageId, PathBuf)>,
}

pub const COMMANDS: [&str; 10] = [
    "/stories",
    "/watch",
    "/answer",
    "/story",
    "/unstory",
    "/audience",
    "/people",
    "/about",
    "/name",
    "/face",
];

fn clock(ms: u64) -> String {
    let s = ms / 1000 % 86_400;
    format!("{:02}:{:02} UTC", s / 3600, s / 60 % 60)
}

/// The day by the calendar: whole years begin in March here, so that a leap day is the last one.
fn date(secs: u32) -> String {
    let days = secs / 86_400 + 719_468;
    let (era, of_era) = (days / 146_097, days % 146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    format!("{}-{month:02}-{day:02}", year + 400 * era + u32::from(month < 3))
}

fn said(who: &str, name: &str, about: &str, photo: Option<Face>) {
    let photo = photo.map_or_else(String::new, |face| {
        let (blob, date) = (face.blob.to_string(), date(face.since));
        let words = tr("[photo {number}, set on {date}]");
        fill(words, &[("number", &blob), ("date", &date)])
    });
    let name = if name.is_empty() { String::new() } else { format!("«{}»", plain(name)) };
    let all = [name, plain(about), photo].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>();
    println!("{who}: {}", if all.is_empty() { "—".into() } else { all.join(" ") });
}

/// The numbers a person has typed: `3 5` or `3,5`. A lone comma is a slip: taken for nobody it would let everybody in.
fn numbers(text: &str) -> Result<Vec<u32>, ClientError> {
    let all = text.split(|c: char| c.is_whitespace() || c == ',').filter(|n| !n.is_empty());
    let all: Result<Vec<u32>, _> = all.map(str::parse).collect();
    all.ok().filter(|all| text.is_empty() || !all.is_empty()).ok_or(ClientError::BadInput)
}

/// A number that means no contact would leave the stories open to somebody they were to be hidden from.
fn contacts(client: &Client, people: &[u32]) -> Result<(), ClientError> {
    let all = client.contacts()?;
    let known = |id: &u32| all.iter().any(|c| c.id == *id);
    if people.iter().all(known) { Ok(()) } else { Err(ClientError::NotFound) }
}

impl Stories {
    /// Tells about new stories, and puts those that were asked for where the person wants them.
    pub fn news(&mut self, client: &Client, quiet: bool) -> Result<(), BoxError> {
        let all = client.stories()?;
        for s in &all {
            if !self.known.contains(&(s.contact, s.id)) && !s.seen && !quiet {
                println!("* {}: {}", name(client, s.contact)?, tr("a new story, see /stories"));
            }
            self.known.insert((s.contact, s.id));
        }
        for (contact, id, path) in std::mem::take(&mut self.wanted) {
            let state = all.iter().find(|s| (s.contact, s.id) == (contact, id)).map(|s| s.state);
            let blob = match state {
                Some(Loaded::Ready(blob)) => Some(blob),
                Some(Loaded::Failed) => {
                    println!("! {}", tr("the story cannot be found now, try again later"));
                    None
                }
                // Hidden again: then not a word about it.
                None => {
                    match is_gone(client, contact) {
                        Ok(false) => println!("! {}", tr("the story is over")),
                        done => go_on(done.map(drop))?,
                    }
                    None
                }
                Some(_) => {
                    self.wanted.push((contact, id, path));
                    continue;
                }
            };
            let Some(blob) = blob else { continue };
            match save(client, &path, |path| client.save_file(blob, path)) {
                Ok(()) => {
                    // It may have ended this very moment: the file is here all the same.
                    if let Err(e) = client.watch_story(contact, &id)
                        && e != ClientError::NotFound
                    {
                        println!("! {}", tr(e.text()));
                    }
                    let words = tr("the story is saved: {file}");
                    println!("* {}", fill(words, &[("file", &path.to_string_lossy())]));
                }
                Err(e) => println!("! {}", tr(e.text())),
            }
        }
        Ok(())
    }

    fn list(&mut self, client: &Client) -> Result<(), BoxError> {
        self.listed.clear();
        for s in client.my_stories()? {
            let (seen, people) = (s.seen.len().to_string(), s.people.to_string());
            let mut line =
                fill(tr("seen by {seen} of {all}"), &[("seen", &seen), ("all", &people)]);
            for (who, at) in s.seen {
                line.push_str(&format!(", {} {}", name(client, who)?, clock(at)));
            }
            if !s.told {
                let done = s.placed.map_or(0, |(here, all)| 100 * here / all.max(1));
                let words = tr("on its way to the mailbox: {percent} %");
                line = fill(words, &[("percent", &done.to_string())]);
            }
            let (number, at) = (self.listed.len() + 1, clock(s.time_ms));
            println!("  {number}. {}, {at}, {} — {line}", tr("you"), sort(s.kind));
            // Only what stands on the screen has a number.
            self.listed.push(Listed::Mine(s.seq));
        }
        for s in client.stories()? {
            let state = match s.state {
                Loaded::Comes { here, all } => {
                    let done = (100 * here / all.max(1)).to_string();
                    fill(tr("a file is arriving: {percent} %"), &[("percent", &done)])
                }
                Loaded::Failed => tr("the story cannot be found now, try again later").into(),
                _ if s.seen => tr("seen").into(),
                _ => tr("new").into(),
            };
            let (number, at) = (self.listed.len() + 1, clock(s.time_ms));
            let who = name(client, s.contact)?;
            println!("  {number}. {who}, {at}, {} — {state}", sort(s.kind));
            self.listed.push(Listed::Theirs(s.contact, s.id));
        }
        if self.listed.is_empty() {
            println!("{}", tr("no stories"));
        }
        Ok(())
    }

    fn nth(&self, number: &str) -> Result<&Listed, ClientError> {
        let number: usize = number.parse().map_err(|_| ClientError::BadInput)?;
        let at = number.checked_sub(1).ok_or(ClientError::NotFound)?;
        self.listed.get(at).ok_or(ClientError::NotFound)
    }

    pub fn command(
        &mut self,
        client: &Client,
        word: &str,
        rest: &str,
        open: Option<u32>,
    ) -> Result<(), BoxError> {
        let (first, tail) =
            rest.split_once(char::is_whitespace).map_or((rest, ""), |(a, b)| (a, b.trim()));
        match word {
            "/stories" => self.list(client)?,
            "/watch" => {
                let Listed::Theirs(contact, id) = *self.nth(first)? else {
                    return Err(ClientError::NotFound.into());
                };
                // Asked before it is loaded: its author will be told only when it is really there.
                if tail.is_empty() || Path::new(tail).exists() {
                    return Err(ClientError::BadInput.into());
                }
                client.open_story(contact, &id)?;
                self.wanted.push((contact, id, tail.into()));
                self.news(client, false)?;
            }
            "/answer" => {
                let Listed::Theirs(contact, id) = *self.nth(first)? else {
                    return Err(ClientError::NotFound.into());
                };
                client.answer_story(contact, &id, tail, is_emoji(tail))?;
            }
            "/story" => {
                // Somebody may become a contact while the photo is being made ready.
                let to = client.who_sees()?;
                let (jpeg, kind) = prepare_photo(&read_most(Path::new(rest), MAX_PICTURE)?)?;
                client.publish_photo(&jpeg, kind, &to)?;
            }
            "/unstory" => match self.nth(first)? {
                Listed::Mine(seq) => client.drop_story(*seq)?,
                Listed::Theirs(..) => return Err(ClientError::NotFound.into()),
            },
            "/audience" => {
                if !rest.is_empty() {
                    let all = match first {
                        "all" => true,
                        "only" => false,
                        _ => return Err(ClientError::BadInput.into()),
                    };
                    let lists: Vec<u32> = client.lists()?.iter().map(|l| l.id).collect();
                    let (lists, people): (Vec<_>, _) =
                        numbers(tail)?.into_iter().partition(|n| lists.contains(n));
                    contacts(client, &people)?;
                    client.set_audience(all, &people, &lists)?;
                }
                audience(client)?;
            }
            "/people" => {
                if !rest.is_empty() {
                    // As it was kept: too long a name has been cut.
                    let called = clean_name(tail)?;
                    let number = |l: &List| l.id.to_string() == called;
                    let all = client.lists()?;
                    // A name may look like the number of a list, also of one that is gone: what looks so is a number.
                    let sure = called.bytes().all(|b| b.is_ascii_digit());
                    let this = |l: &List| if sure { number(l) } else { l.name == called };
                    let mut all = all.into_iter().filter(this);
                    let old = all.next();
                    if sure && old.is_none() {
                        return Err(ClientError::NotFound.into());
                    }
                    // Two made in the window may have one name: then only the number will do.
                    if all.next().is_some() {
                        return Err(ClientError::BadInput.into());
                    }
                    if first == "off" {
                        client.drop_list(old.ok_or(ClientError::NotFound)?.id)?;
                    } else {
                        // `1, 3 Work` must not become a list `3 Work`, nor a lone comma empty one.
                        let all = first.split(',').map(str::parse);
                        let people: Vec<u32> =
                            all.collect::<Result<_, _>>().map_err(|_| ClientError::BadInput)?;
                        contacts(client, &people)?;
                        let name = old.as_ref().map_or(tail, |l| &l.name);
                        client.put_list(old.as_ref().map(|l| l.id), name, &people)?;
                    }
                }
                for l in client.lists()? {
                    println!("{}: {} — {}", l.id, l.name, names(client, &l.people)?);
                }
            }
            "/about" | "/name" => {
                let set = if word == "/name" { Client::set_name } else { Client::set_about };
                if !rest.is_empty() {
                    set(client, if rest == "off" { "" } else { rest })?;
                }
                profiles(client, open)?;
            }
            _ => {
                let raw = match rest {
                    "off" => None,
                    _ => Some(read_most(Path::new(rest), MAX_PICTURE)?),
                };
                client.set_photo(raw.as_deref())?;
                profiles(client, open)?;
            }
        }
        Ok(())
    }
}

fn names(client: &Client, people: &[u32]) -> Result<String, BoxError> {
    let all: Result<Vec<_>, _> =
        people.iter().map(|id| Ok(format!("{} ({id})", name(client, *id)?))).collect();
    all.map(|all: Vec<_>| all.join(", "))
}

fn audience(client: &Client) -> Result<(), BoxError> {
    let a = client.audience()?;
    let lists = client.lists()?.into_iter().filter(|l| a.lists.contains(&l.id));
    let lists = lists.map(|l| format!("«{}» ({})", l.name, l.id));
    let who = names(client, &a.people)?;
    let who = lists.chain(Some(who).filter(|w| !w.is_empty())).collect::<Vec<_>>().join(", ");
    let words = match a.all {
        true if who.is_empty() => tr("stories are shown to all contacts, now {count}"),
        true => tr("stories are shown to all contacts, now {count}, but not to: {names}"),
        false => tr("stories are shown to {count}, only to: {names}"),
    };
    let count = client.readers()?.len().to_string();
    println!("{}", fill(words, &[("count", &count), ("names", &who)]));
    Ok(())
}

/// What we say about ourselves, and what the contact in the open chat does.
fn profiles(client: &Client, open: Option<u32>) -> Result<(), BoxError> {
    let mine = client.card()?;
    said(tr("you"), &mine.name, &mine.about, mine.photo);
    if let Some(c) = client.contacts()?.into_iter().find(|c| Some(c.id) == open) {
        said(&c.name, &c.calls.unwrap_or_default(), &c.about, c.photo);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_those_of_the_calendar() {
        let days = [0, 951_782_399, 951_782_400, 1_709_164_800, 1_798_588_800, u32::MAX];
        let told =
            ["1970-01-01", "2000-02-28", "2000-02-29", "2024-02-29", "2026-12-30", "2106-02-07"];
        assert_eq!(days.map(date), told);
        assert_eq!(numbers("3, 5 7"), Ok(vec![3, 5, 7]));
        assert_eq!(numbers("3 Anna"), Err(ClientError::BadInput));
        assert_eq!((numbers(""), numbers(" , ")), (Ok(vec![]), Err(ClientError::BadInput)));
    }
}
