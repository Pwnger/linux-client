//! The console client for Linux: everything the core can do, without graphics.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::IsTerminal;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use msgr_core::channels::ChannelView;
use msgr_core::client::{Client, ClientError, ContactView, Event, Options, Status};
use msgr_core::db::DbError;
use msgr_core::echoes::brief;
use msgr_core::groups::{GroupView, MemberView};
use msgr_core::identity::{Fingerprint, Seed};
use msgr_core::media::{MAX_PICTURE, MAX_SAMPLES, encode_voice, prepare_photo, read_most};
use msgr_core::model::{Body, Kind, Message, MessageStatus, Reacted, Spot, Standing};
use msgr_core::styled::{BOLD, ITALIC, STRIKE, Styled, UNDERLINE};
use msgr_net::net::State;
use msgr_net::tor::{missing, parse_bridges, parse_countries, show_countries};
use msgr_words::first::{COMPLAINTS, Paper, consent};
use msgr_words::{Files, choose, closest, fill, span, system, tr};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use rustix::io::Errno;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::sync::broadcast::error::RecvError;
use zeroize::Zeroizing;

/// Languages other than English: core/docs/translation.md.
const PO: Files = include!(concat!(env!("OUT_DIR"), "/po.rs"));

mod cards;
mod first;
mod stories;
mod tongues;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Every command is translated apart from the others: a new one does not spoil the rest.
fn text() -> &'static [&'static str] {
    &[
        "pwnger-cli <database file>  the password is asked for or taken from MSGR_PASSWORD",
        "  /invite [name]           invite: prints a link; without a name the contact is called as they call themselves",
        "  /join <link> [name]      accept an invitation",
        "  /list, /open <number>    contacts; pick one and just type",
        "  /photo <file>, /file <file>   send a photo or any file as it is",
        "  /photo-once <file>       a photo that can be viewed once",
        "  /save <number> <file>    save an attachment",
        "  /voice <file>, /voice-once <file>   a voice message: 16-bit samples without a header, mono, 16 kHz",
        "  /get [N], /pause [N]     receive a big file; stop, it will go on later",
        "  /delete <N>              delete the Nth message from the end here and take it out of the queue;\n                           a delivery already under way may succeed, a channel post stays in the channel",
        "  /reply <N> <text>        reply to the Nth message from the end",
        "  /react <emoji>|off [N]   react to the last message you received or to the Nth from the end",
        "  /timer 5m|1h|1d|1w|off   new messages disappear this long after you have sent them or they were shown\n                           to you; what is already printed in the terminal stays there",
        "  /code, /verified on|off  security code and the mark that it matched",
        "  /find <words>            search in all chats",
        "  /show <N>                the hidden words of the Nth message from the end, or who has ticked what in\n                           a list; `**words**` in your own message are hidden the same way",
        "  /media                   photos, voices, videos and files of the open chat, the earliest first",
        "  /todo <title>: <point>; <point>   a list that everybody in the chat can tick: up to 32 points, each up to\n                           100 characters",
        "  /tick <point> [N], /untick <point> [N]   in the last list or in the Nth message from the end",
        "  /pin-message <N>, /pinned, /unpin-message <number>   pin a message for everybody in the chat, see those\n                           pinned, take one off",
        "  /pin on|off              keep the open chat first in the list",
        "  /hide, /hide off         hide the open chat under a password of its own; /find alone asks\n                           for it unseen and shows the chat until /conceal",
        "  /drop-hidden yes         delete everything hidden if the password is forgotten",
        "  /rename <name>, /remove <number>   rename, delete a contact or a group with its messages",
        "  /block [number]          show nothing from this person any more; in a group, the number of a member",
        "  /unblock [number]        show them again",
        "  /blocked [number]        everybody you have blocked; with a number, unblocks that person",
        "  /report                  where to complain about a person, a group or a channel",
        "Groups",
        "  /group <your name> <title>       a new group led by you",
        "  /add <contact number>, /members  invite into the open group, who is in it",
        "  /kick <number in the list>       remove a member or withdraw an invitation",
        "  /confirm                         the group came back from a backup and its list is right",
        "  /accept <group number> <your name>   agree; the members will see this name",
        "  /leave                   leave or decline; for the leader, dissolve the group",
        "  /write <number in the list>      write to a member privately",
        "Stickers",
        "  /stickers [emoji]        your sets, or what goes with an emoji",
        "  /sticker <set> <number>, /sticker <picture file>   send one of them, or make one of a picture",
        "  /sticker keep <N>        keep the sticker of the Nth message from the end among yours;\n                           those of the program itself are always there",
        "  /sticker my <number>, /sticker drop <number>   send one of your own or remove it",
        "  /set add <file>|<N>      add a set from a file or from the Nth message from the end",
        "  /set send|remove <set>, /set save <set> <file>   pass on, remove or save a set you have added",
        "Translation, on this computer only",
        "  /languages               your language, those that are here and those that can be had",
        "  /language add <code>, /language drop <code>   download a language that others write in, through Tor or\n                           directly, and remove it; en is the general package that every language needs",
        "  /language my <code>      the language to translate into: that of the system, if there is one",
        "  /translate on|off        translate the last 20 messages of the open chat and all new ones",
        "  /translate <N>           translate the Nth message from the end",
        "Channels",
        "  /channel <title>         a new channel: only you write, everyone with the link reads",
        "  /follow <link>, /link    read a channel; the link to the open channel",
        "  /views                   how many have seen the latest posts of the open channel, and their reactions",
        "  /reactions on|off        let the readers of your channel react to its posts; nobody sees who did",
        "Stories and profile",
        "  /stories                 stories of your contacts and yours; each lives for 24 hours",
        "  /watch <number> <file>   load a story and save it to a file; its author will see who did and when",
        "  /answer <number> <text>  reply to a story in the chat; an emoji alone is a reaction",
        "  /story <photo file>, /unstory <number>   publish a photo for 24 hours; take a story back",
        "  /audience all|only [numbers]   show your stories to all but these contacts and lists, or only to them",
        "  /people <numbers,with,commas> <list>, /people off <list>   your lists of contacts, by name or number;\n                           nobody else sees them",
        "  /name <name>|off         your name for your contacts, up to 16 characters",
        "  /about <text>|off        a line about yourself, up to 64 characters; without text, what is said now",
        "  /face <file>|off         your photo",
        "Network",
        "  /status                  connection to Tor, mailbox, queue",
        "  /log, /reconnect         the log of the Tor connection; start it over",
        "  /bridges <file>|off      your own Tor bridges, one per line; built-in ones are tried without asking",
        "  /only-bridges on|off     never contact the Tor network directly",
        "  /avoid RU BY|off         countries not to enter Tor through;\n                           5eyes, 9eyes, 14eyes mean all the 5, 9 and 14 Eyes countries;\n                           a bridge of your own is used wherever it is",
        "  /mailbox <link>|off      a mailbox keeps letters while you are away",
        "  /direct on|off           keep your own service; off means the mailbox only",
        "Without internet",
        "  /export <file>, /import <file>   exchange with a bundle",
        "  /near on|off             exchange with devices nearby",
        "  /share on|off            people nearby may use your internet",
        "  /words                   24 recovery words",
        "  /backup <file>           all chats in one file; only the 24 words open it:\n                           a new database asks for it after the words",
        "  /duress, /duress off     the duress password: instead of logging in it erases everything for\n                           good and opens a new identity; only the 24 words bring yours back",
        "  /delete-account yes      erase the messages, contacts, keys and earlier databases here for good and quit;\n                           contacts are not told",
        "  /terms, /privacy         the terms of use and the privacy policy",
        "  /quit",
    ]
}

fn help() -> String {
    text().iter().copied().map(tr).collect::<Vec<_>>().join("\n")
}

/// Core errors speak the person's language, others stay as they are.
fn explain(e: &BoxError) -> String {
    let known = e.downcast_ref::<ClientError>().copied();
    let known = known.or_else(|| e.downcast_ref::<msgr_net::Error>().copied().map(Into::into));
    known.map_or_else(|| e.to_string(), |e| tr(e.text()).to_owned())
}

/// Linux drops the rest of a longer line typed in a terminal, perhaps in the middle of a character, and tells nobody.
const LINE: usize = 4095;

#[tokio::main]
async fn main() -> std::process::ExitCode {
    msgr_guard::harden();
    choose(PO, closest(PO, &system()));
    let done = run().await;
    msgr_core::db::finish_erasing();
    match done {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("! {}", explain(&e));
            // Not `return`: the read of the terminal would keep the program until the next Enter.
            std::process::exit(1)
        }
    }
}

async fn run() -> Result<(), BoxError> {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    if path.as_deref().is_some_and(|p| p == "--version" || p == "-V") {
        println!("pwnger-cli {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    // `--help` too, or it would become the name of a new database. One that is really called so opens as `./--help`.
    let Some(path) = path.filter(|p| !p.as_os_str().as_encoded_bytes().starts_with(b"-")) else {
        println!("{}", help());
        return Ok(());
    };
    let client =
        if path.exists() || !talks() { open(&path, &password()?)? } else { first::start(&path)? };
    let client = Arc::new(client);
    client.speaks(vec![system()]);
    let mut events = client.events();
    let running = tokio::spawn({
        let client = client.clone();
        async move { client.run().await }
    });
    let mut lines = BufReader::new(tokio::io::stdin()).split(b'\n');
    let (mut current, mut listed) = (None, HashMap::new());
    // A chat was named and did not open.
    let mut missed = false;
    let (mut shown, mut places, mut feeds) = (Shown::default(), HashMap::new(), HashMap::new());
    // Those we wait for. Only they are news once connected: not the ones of the last time, not a hidden chat found again.
    let mut awaited: HashSet<u32> = HashSet::new();
    let waits =
        |all: &[ContactView]| all.iter().filter(|c| !c.confirmed).map(|c| c.id).collect::<Vec<_>>();
    awaited.extend(waits(&client.contacts()?));
    shown.stories.news(&client, true)?;
    let mut net = State::Off;
    // Killed at once, the program would leave a database half erased: see `finish_erasing`.
    let mut ends = vec![signal(SignalKind::interrupt())?, signal(SignalKind::terminate())?];
    // Without a terminal `nohup` has asked to stay after it is closed.
    if std::io::stdin().is_terminal() {
        ends.push(signal(SignalKind::hangup())?);
    }
    loop {
        tokio::select! {
            () = told_to_end(&mut ends) => {
                if shown.aside {
                    // The terminal may be gone: what follows is done all the same.
                    let _ = first::end_aside();
                }
                // A database that was not closed is read through whole at the next start.
                running.abort();
                let _ = running.await;
                drop((client, events));
                msgr_core::db::finish_erasing();
                std::process::exit(130);
            }
            line = lines.next_segment() => {
                let aside = std::mem::take(&mut shown.aside);
                if aside {
                    // As above: a terminal that is gone is noticed by the line itself.
                    let _ = first::end_aside();
                }
                let Some(line) = line? else { return Ok(()) };
                if aside {
                    continue;
                }
                let long = line.len() >= LINE && std::io::stdin().is_terminal();
                // It may have named another chat, and what is typed next was meant for that one.
                // A long text is only cut, often in the middle of a letter.
                let broken = !long && std::str::from_utf8(&line).is_err();
                let slash = String::from_utf8_lossy(&line).trim_start().starts_with('/');
                if slash && long || broken {
                    (missed, current) = (true, None);
                    client.set_active(None);
                }
                if long {
                    println!("! {}", tr("nothing was sent: a terminal gives only the first 4095 bytes of a line. Send it in parts or as a file"));
                    continue;
                }
                let Ok(line) = String::from_utf8(line) else {
                    println!("! {}", explain(&ClientError::BadInput.into()));
                    continue;
                };
                let (line, open) = (line.trim(), current);
                if line == "/delete-account yes" {
                    break;
                }
                let done =
                    command(&client, &mut shown, line, &mut current, &mut listed, &mut awaited);
                let opens = ["/write", "/open", "/accept", "/group", "/channel", "/follow"];
                let mut words = line.split_whitespace();
                let word = words.next().unwrap_or_default();
                if opens.contains(&word) {
                    missed = done.is_err();
                    if missed {
                        // What is typed next was meant for that one, not for whoever was open before.
                        current = None;
                        client.set_active(None);
                    }
                }
                match done {
                    Ok(true) => {
                        let gone = words.next().filter(|_| word == "/remove");
                        let gone = gone.and_then(|id| id.parse().ok());
                        let gone = gone.or(open.filter(|_| line == "/leave"));
                        // A hidden chat has no name either, but it cannot be removed.
                        if let Some(id) = gone {
                            match is_gone(&client, id) {
                                Ok(true) => shown.forget(id),
                                done => go_on(done.map(drop))?,
                            }
                        }
                    }
                    Ok(false) => return Ok(()),
                    Err(e) => go_on(Err(e))?,
                }
                // At once, not when the news of it comes: the next command may name the letter just sent by its place.
                // And what came while the chat was hidden has not been printed yet.
                // Over the words of /words nothing is printed: the news waits below.
                if let Some(id) = current.filter(|_| !shown.aside) {
                    go_on(show(&client, id, &mut shown))?;
                }
            }
            // News would be printed over the words and wiped with them.
            event = events.recv(), if !shown.aside => go_on((|| {
                let people = matches!(event, Err(RecvError::Lagged(_)) | Ok(Event::Contacts));
                match event {
                    // We fell behind: a message from any contact may have been missed.
                    Err(RecvError::Lagged(_)) => {
                        let groups = client.groups()?.into_iter().map(|g| g.id);
                        let channels = client.channels()?.into_iter().map(|c| c.id);
                        let people = client.contacts()?.into_iter().map(|c| c.id);
                        for id in people.chain(groups).chain(channels) {
                            go_on(show(&client, id, &mut shown))?;
                        }
                        shown.stories.news(&client, false)?;
                    }
                    Ok(Event::Messages(id)) => go_on(show(&client, id, &mut shown))?,
                    Ok(Event::Stories) => shown.stories.news(&client, false)?,
                    Ok(Event::Status) => {
                        let now = client.status().net;
                        let news = matches!(now, State::Ready | State::Blocked | State::Offline);
                        if news && std::mem::replace(&mut net, now) != now {
                            println!("* {}", network(now));
                        }
                    }
                    _ => {}
                }
                if people {
                    let people = client.contacts()?;
                    // Hidden or gone: when it is back, nobody has just connected.
                    awaited.retain(|id| people.iter().any(|c| c.id == *id));
                    awaited.extend(waits(&people));
                    for c in people.iter().filter(|c| c.confirmed) {
                        if awaited.remove(&c.id) {
                            let name = format!("{} ({})", c.name, c.id);
                            println!("* {}", fill(tr("connected: {name}"), &[("name", &name)]));
                            // Only the first one: every look into a chat lets more files come unasked.
                            if current.is_none() && !missed {
                                current = Some(c.id);
                                client.set_active(current);
                            }
                        }
                    }
                    let (groups, channels) = (client.groups()?, client.channels()?);
                    // Whatever has gone is news when it comes back.
                    places.retain(|id, _| groups.iter().any(|g| g.id == *id));
                    feeds.retain(|id, _| channels.iter().any(|c| c.id == *id));
                    for g in groups {
                        // The same thing is not repeated: news is a change of our standing in the group.
                        if places.insert(g.id, g.standing) != Some(g.standing) {
                            println!("* {} ({}): {}", g.name, g.id, standing(&g));
                        }
                    }
                    for c in channels {
                        let now = (c.name.is_empty(), c.broken);
                        if feeds.insert(c.id, now) != Some(now) {
                            println!("* {} ({}): {}", title(&c), c.id, feed(&c));
                        }
                    }
                }
                Ok(())
            })())?,
        }
    }
    running.abort();
    // It ends with "aborted", as it was told to.
    let _ = running.await;
    drop((client, events));
    erase(&path).await?;
    println!("{}", tr("Deleted. Nothing of the account is left here."));
    Ok(())
}

async fn told_to_end(ends: &mut [Signal]) {
    std::future::poll_fn(|cx| {
        let told = ends.iter_mut().any(|end| end.poll_recv(cx).is_ready());
        if told { Poll::Ready(()) } else { Poll::Pending }
    })
    .await;
}

/// What is left of the exchanges closes the database when it ends.
async fn erase(path: &Path) -> Result<(), BoxError> {
    for _ in 0..100 {
        match Client::destroy(path) {
            Err(ClientError::Db(DbError::Busy)) => {
                tokio::time::sleep(Duration::from_millis(100)).await
            }
            done => return Ok(done?),
        }
    }
    Err(ClientError::Db(DbError::Busy).into())
}

/// A person sits at the other end, not a script.
fn talks() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// A disk that is full or fails is no reason to leave. Once the duress password was given there is nothing more to show.
fn go_on(done: Result<(), BoxError>) -> Result<(), BoxError> {
    match done {
        Err(e) if e.downcast_ref() != Some(&ClientError::Db(DbError::Erased)) => {
            println!("! {}", explain(&e));
            Ok(())
        }
        done => done,
    }
}

/// Asked for every time it is needed: kept, it would lie in memory for as long as the program runs.
fn password() -> Result<Zeroizing<String>, BoxError> {
    if let Ok(p) = std::env::var("MSGR_PASSWORD") {
        return Ok(Zeroizing::new(p));
    }
    Ok(Zeroizing::new(rpassword::prompt_password(tr("Database password: "))?))
}

fn options() -> Options {
    Options { nameless: msgr_words::nameless, ..Options::default() }
}

fn open(path: &Path, password: &str) -> Result<Client, BoxError> {
    if path.exists() {
        return Ok(Client::open(path, password, options())?);
    }
    println!("{} /terms, /privacy", consent());
    // Whole lines: a script reads them one by one.
    println!(
        "{}",
        tr("A new identity. To restore an old one enter its 24 words, otherwise press Enter:")
    );
    let words = first::answer()?;
    let mut copy = Zeroizing::new(String::new());
    let seed = if words.is_empty() {
        Seed::generate()
    } else {
        println!("{}", tr("The backup file if you have one, otherwise press Enter:"));
        copy = first::answer()?;
        Seed::from_words(&words)
    };
    let (seed, copy) = (seed.map_err(ClientError::from)?, &*copy);
    let client = if copy.is_empty() {
        Client::create(path, password, &seed, options())?
    } else {
        Client::restore(path, password, &seed, Path::new(copy), options())?
    };
    done(!copy.is_empty());
    Ok(client)
}

fn done(copied: bool) {
    if copied {
        let words =
            tr("Now erase the database on the old device: two copies of one identity get in \
             each other's way. What appeared after the backup has not come back.");
        println!("{words}");
    }
    println!("{}", tr("Done. /words shows the recovery words."));
}

fn network(state: State) -> String {
    match state {
        State::Off => tr("the network is off").into(),
        State::Starting(done) => {
            fill(tr("connecting to Tor: {percent} %"), &[("percent", &done.to_string())])
        }
        State::Ready => tr("online through Tor").into(),
        State::Offline => tr("there is no internet, waiting for it").into(),
        State::Blocked => {
            tr("the Tor network cannot be reached, trying again; bridges may help: /bridges").into()
        }
    }
}

fn status(s: Status) -> String {
    let on = |on| if on { tr("yes") } else { tr("no") };
    let mailbox = match s.mailbox {
        Some(true) => tr("works"),
        Some(false) => tr("does not answer"),
        None => "—",
    };
    [
        network(s.net),
        fill(tr("mailbox: {value}"), &[("value", mailbox)]),
        fill(tr("waiting to be sent: {value}"), &[("value", &s.waiting.to_string())]),
        fill(tr("nearby exchange: {value}"), &[("value", on(s.offline))]),
        fill(tr("devices nearby: {value}"), &[("value", &s.nearby.to_string())]),
        fill(tr("through people nearby: {value}"), &[("value", on(s.carried))]),
        fill(tr("sharing internet: {value}"), &[("value", on(s.share))]),
    ]
    .join("; ")
}

fn standing(g: &GroupView) -> String {
    match g.standing {
        Standing::Invited => fill(
            tr(
                "{name} invites you to the group: /accept {number} <your name>. The members will learn \
                 that name, your permanent identifier, the same in all groups, and when you are online",
            ),
            &[("name", &g.leader), ("number", &g.id.to_string())],
        ),
        Standing::Agreed => tr("waiting for the leader").into(),
        Standing::Member if g.leads => tr("you lead the group").into(),
        Standing::Member => tr("you are in the group").into(),
        Standing::Out => tr("you are no longer in the group").into(),
    }
}

fn title(c: &ChannelView) -> &str {
    if c.name.is_empty() { tr("channel") } else { &c.name }
}

fn feed(c: &ChannelView) -> &'static str {
    if c.broken {
        tr("the log does not continue what you have read: the owner restored an old copy or shows \
             different things to different people; reading has stopped. To start over, remove the \
             channel and follow the link again")
    } else if c.mine {
        tr("your channel")
    } else if c.name.is_empty() {
        tr("looking for the owner")
    } else {
        tr("you read this channel")
    }
}

/// Who stood under which number when `/members` was printed last. The list may have changed since, and the number
/// must not come to mean somebody else.
type Listed = HashMap<u32, Vec<Fingerprint>>;

fn member(
    client: &Client,
    group: u32,
    number: u32,
    listed: &Listed,
) -> Result<MemberView, BoxError> {
    let all = listed.get(&group).ok_or_else(|| {
        let words = tr("first look at the numbers: /open {group}, then /members");
        fill(words, &[("group", &group.to_string())])
    })?;
    let at = (number as usize).checked_sub(1).ok_or(ClientError::NotFound)?;
    let peer = all.get(at).ok_or(ClientError::NotFound)?;
    let g = client.groups()?.into_iter().find(|g| g.id == group).ok_or(ClientError::NotFound)?;
    let mut now = g.members.into_iter().chain(g.invited);
    Ok(now.find(|m| m.peer == *peer).ok_or(ClientError::NotFound)?)
}

fn members(g: &GroupView) {
    println!("{} ({}): {}", g.name, g.id, standing(g));
    for (n, m) in g.members.iter().enumerate() {
        let mut notes = Vec::new();
        if m.me {
            notes.push(tr("you"));
        } else if m.contact.is_none() {
            notes.push(tr("not connected yet"));
        } else if m.verified {
            notes.push(tr("verified"));
        }
        if m.leader {
            notes.push(tr("leader"));
        }
        if m.blocked {
            notes.push(tr("You have blocked this person"));
        }
        println!("  {}. {} {}", n + 1, m.name, notes.join(", "));
    }
    for (n, m) in g.invited.iter().enumerate() {
        println!("  {}. {} — {}", g.members.len() + n + 1, m.name, tr("invited"));
    }
    if g.unsure {
        let words = tr(
            "the group came back from a backup, and whoever you removed after it is in the list again. Remove them once more, then say {command}: until then nobody gets the list, and you cannot write to the group",
        );
        println!("! {}", fill(words, &[("command", "/confirm")]));
    }
    if g.split {
        println!(
            "! {}",
            tr("members have different lists: check who is in the group with the leader in person")
        );
    }
    if g.stale {
        println!("! {}", tr("there is a newer list, waiting for it from the leader"));
    }
}

/// `false` means exit.
fn command(
    client: &Client,
    shown: &mut Shown,
    line: &str,
    current: &mut Option<u32>,
    listed: &mut Listed,
    awaited: &mut HashSet<u32>,
) -> Result<bool, BoxError> {
    let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let rest = rest.trim();
    // A hidden chat does not exist until its password is named, not even by its number.
    let chosen = || -> Result<u32, BoxError> {
        let id = current.ok_or_else(|| tr("no chat is open: /open <number>"))?;
        name(client, id).map(|_| id)
    };
    let number = |text: &str| text.parse::<u32>().map_err(|_| ClientError::BadInput);
    let on = match rest {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(ClientError::BadInput),
    };
    match word {
        "" => {}
        "/quit" => return Ok(false),
        // Without the "yes".
        "/delete-account" => return Err(ClientError::BadInput.into()),
        "/invite" => {
            let (id, link) = client.invite(rest)?;
            awaited.insert(id);
            println!("{}", *link);
        }
        "/join" => {
            let (link, name) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            // It may be there before we hear of it. A link used once more leads to somebody we know, perhaps in a hidden
            // chat: that one is not in the list, and nobody has just connected.
            let met: Vec<u32> =
                client.contacts()?.iter().filter(|c| c.confirmed).map(|c| c.id).collect();
            let id = client.join(link, name)?;
            let shown = client.contacts()?.iter().any(|c| c.id == id);
            awaited.extend((shown && !met.contains(&id)).then_some(id));
        }
        _ if cards::COMMANDS.contains(&word) => cards::command(client, shown, word, rest, chosen)?,
        _ if stories::COMMANDS.contains(&word) => {
            shown.stories.command(client, word, rest, *current)?;
        }
        "/list" => {
            let new = |count: u32| fill(tr("new: {count}"), &[("count", &count.to_string())]);
            let mut lines = Vec::new();
            let told: HashSet<u32> =
                client.stories()?.iter().filter(|s| !s.seen).map(|s| s.contact).collect();
            for c in client.contacts()? {
                let state = if c.blocked {
                    tr("You have blocked this person")
                } else if c.expired {
                    tr("the invitation has expired")
                } else if !c.confirmed {
                    tr("waiting for a reply")
                } else if c.online {
                    tr("online")
                } else {
                    ""
                };
                let via = c.via.filter(|_| !c.verified).map_or_else(String::new, |group| {
                    let via = tr("through the group “{group}”");
                    format!(" ({})", fill(via, &[("group", &group)]))
                });
                let state = if state.is_empty() { String::new() } else { format!(" — {state}") };
                let story = if told.contains(&c.id) { tr(", a new story") } else { "" };
                let line = format!("{}: {}{via}{state}, {}{story}", c.id, c.name, new(c.unread));
                lines.push((c.pinned, c.hidden, line));
            }
            for g in client.groups()? {
                let line = format!("{}: [{}] — {}, {}", g.id, g.name, standing(&g), new(g.unread));
                lines.push((g.pinned, g.hidden, line));
            }
            for c in client.channels()? {
                let line = format!("{}: #{} — {}, {}", c.id, title(&c), feed(&c), new(c.unread));
                lines.push((c.pinned, c.hidden, line));
            }
            lines.sort_by_key(|(pinned, ..)| !pinned);
            for (pinned, hidden, line) in lines {
                let pinned = if pinned { "^ " } else { "" };
                let hidden = if hidden { format!(" ({})", tr("hidden")) } else { String::new() };
                println!("{pinned}{line}{hidden}");
            }
        }
        "/group" => {
            let (me, name) = rest.split_once(char::is_whitespace).ok_or(ClientError::BadInput)?;
            *current = Some(client.create_group(name, me)?);
            client.set_active(*current);
        }
        "/channel" | "/follow" => {
            let make =
                if word == "/channel" { Client::create_channel } else { Client::follow_channel };
            *current = Some(make(client, rest)?);
            client.set_active(*current);
            if word == "/channel" && !client.addresses()?.1 {
                println!(
                    "! {}",
                    tr(
                        "the program keeps a service for the channel, although it is off for letters"
                    )
                );
            }
        }
        "/link" => {
            let open = chosen()?;
            let c = client.channels()?.into_iter().find(|c| c.id == open);
            println!("{}", *c.ok_or(ClientError::NotFound)?.link);
        }
        "/views" => {
            // The lines about pins stand between the posts: further back until there are fifty or no more.
            let (chat, mut far, mut all) = (chosen()?, 50, Vec::new());
            client.channels()?.iter().find(|c| c.id == chat).ok_or(ClientError::NotFound)?;
            while all.len() < 50 && far <= 50 * 64 {
                all = client.messages(chat, far)?;
                let whole = all.len() < far;
                all.retain(|m| m.echo.is_some());
                far = if whole { usize::MAX } else { far * 2 };
            }
            for (m, echo) in all.iter().rev().take(50).rev().filter_map(|m| Some((m, m.echo?))) {
                let marks: Vec<_> = m.reactions.iter().map(counted).collect();
                println!("{}\t{}  {}", brief(echo.views), gist(&m.body), marks.join("  "));
            }
        }
        "/reactions" => client.set_channel_reactions(chosen()?, on?)?,
        "/add" => {
            let who = number(rest)?;
            name(client, who)?;
            client.invite_to_group(chosen()?, who)?;
        }
        "/kick" => {
            let group = chosen()?;
            client.remove_member(group, &member(client, group, number(rest)?, listed)?.peer)?;
        }
        "/accept" => {
            let (group, me) = rest.split_once(char::is_whitespace).ok_or(ClientError::BadInput)?;
            client.join_group(number(group)?, me)?;
            *current = Some(number(group)?);
            client.set_active(*current);
        }
        // A number is for another chat, and this one would be left.
        "/leave" if !rest.is_empty() => return Err(ClientError::BadInput.into()),
        "/leave" => {
            let id = chosen()?;
            let mut groups = client.groups()?.into_iter();
            if !groups.any(|g| g.id == id && g.standing == Standing::Invited) {
                client.leave_group(id)?;
            } else if client.decline_group(id)? {
                *current = None;
                client.set_active(None);
            }
        }
        "/members" => {
            let group = chosen()?;
            let g = client.groups()?.into_iter().find(|g| g.id == group);
            let g = g.ok_or(ClientError::NotFound)?;
            members(&g);
            listed.insert(group, g.members.iter().chain(&g.invited).map(|m| m.peer).collect());
        }
        "/confirm" => client.confirm_group(chosen()?)?,
        "/write" => {
            let contact = member(client, chosen()?, number(rest)?, listed)?.contact;
            let contact = contact.ok_or(ClientError::NotFound)?;
            client.show_contact(contact)?;
            *current = Some(contact);
            client.set_active(*current);
        }
        "/open" => {
            let id = number(rest)?;
            name(client, id)?;
            *current = Some(id);
            client.set_active(*current);
        }
        "/rename" => client.rename(chosen()?, rest)?,
        "/block" | "/unblock" => {
            let (chat, on) = (chosen()?, word == "/block");
            if rest.is_empty() {
                client.block(chat, on)?;
            } else {
                client.block_person(&member(client, chat, number(rest)?, listed)?.peer, on)?;
            }
            let done = if on {
                tr("You have blocked this person")
            } else {
                tr("This person is not blocked any more")
            };
            println!("* {done}");
        }
        "/blocked" => {
            let all = client.blocked()?;
            if !rest.is_empty() {
                // No chat has this number. Until the list has been seen, a number says nothing.
                let seen = listed.get(&0).ok_or(ClientError::NotFound)?;
                let at = (number(rest)? as usize).checked_sub(1).ok_or(ClientError::NotFound)?;
                let peer = seen.get(at).ok_or(ClientError::NotFound)?;
                let who = all.iter().find(|b| b.peer == *peer).ok_or(ClientError::NotFound)?;
                client.block_person(&who.peer, false)?;
                println!("* {}", tr("This person is not blocked any more"));
                return Ok(true);
            }
            if all.is_empty() {
                println!("{}", tr("You have not blocked anyone"));
            }
            all.iter().enumerate().for_each(|(n, b)| println!("{}. {}", n + 1, b.name));
            listed.insert(0, all.iter().map(|b| b.peer).collect());
        }
        "/report" => {
            let words = tr(
                "Write to {address} what happened. We do not have your messages and cannot erase them from other devices.",
            );
            println!("{}", fill(words, &[("address", COMPLAINTS)]));
        }
        "/remove" => {
            let (id, yes) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let id = number(id)?;
            name(client, id)?;
            let leads = client
                .groups()?
                .iter()
                .any(|g| g.id == id && g.leads && g.standing == Standing::Member);
            if yes != "yes" && (leads || client.channels()?.iter().any(|c| c.id == id && c.mine)) {
                let words =
                    tr("it will end for everyone and cannot be undone; if you are sure: {command}");
                println!("! {}", fill(words, &[("command", &format!("/remove {id} yes"))]));
                return Ok(true);
            }
            if client.groups()?.iter().any(|g| g.id == id) {
                client.remove_group(id)?;
            } else if client.channels()?.iter().any(|c| c.id == id) {
                client.remove_channel(id)?;
            } else {
                let shared = client.shared_groups(id)?.join(", ");
                client.remove_contact(id)?;
                if !shared.is_empty() {
                    let words = tr(
                        "the messages are deleted, but you stay connected while you share groups: {groups}",
                    );
                    println!("* {}", fill(words, &[("groups", &shared)]));
                }
            }
            *current = current.filter(|c| *c != id);
        }
        "/timer" => {
            if !rest.is_empty() {
                client.set_timer(chosen()?, seconds(rest).ok_or(ClientError::BadInput)?)?;
            }
            println!("{}", timer(client.timer(chosen()?)?));
        }
        "/languages" => tongues::list(client)?,
        "/language" => tongues::language(client, rest)?,
        "/translate" => tongues::translate(client, shown, chosen()?, rest)?,
        "/react" => {
            let (emoji, back) =
                rest.split_once(char::is_whitespace).map_or((rest, None), |(e, n)| (e, Some(n)));
            let back = back.map(|n| n.trim().parse().map_err(|_| ClientError::BadInput));
            let seq = letter(client, shown, chosen()?, back.transpose()?)?;
            if emoji.is_empty() {
                return Err(ClientError::BadInput.into());
            }
            client.react(chosen()?, seq, if emoji == "off" { "" } else { emoji })?;
        }
        "/reply" => {
            let (back, text) = rest.split_once(char::is_whitespace).ok_or(ClientError::BadInput)?;
            let back = back.parse().map_err(|_| ClientError::BadInput)?;
            let to = letter(client, shown, chosen()?, Some(back))?;
            client.answer_text(chosen()?, Some(to), text.trim())?;
        }
        "/find" => {
            let query = first::unseen(rest)?;
            let rest = query.as_str();
            if client.reveal(rest)? {
                println!("* {}", tr("hidden chats are shown until /conceal"));
                return Ok(true);
            }
            let found = client.search(rest, None)?;
            if found.is_empty() {
                println!("{}", tr("nothing found"));
            }
            for f in found.into_iter().rev() {
                let who = if f.message.outgoing { tr("you") } else { "" };
                let who = f.message.from.as_ref().map_or(who, |(_, name)| name);
                let who = if who.is_empty() { String::new() } else { format!("{who}: ") };
                println!("{} ({}): {who}{}", name(client, f.chat)?, f.chat, plain(&f.excerpt));
            }
        }
        "/pin" => client.pin(chosen()?, on?)?,
        "/hide" if rest == "off" => client.unhide(chosen()?)?,
        "/hide" => {
            let id = chosen()?;
            client.hide(id, &first::secret(rest)?)?;
            awaited.remove(&id);
            listed.clear();
            shown.stories.listed.clear();
            *current = None;
            client.set_active(None);
        }
        "/conceal" => {
            client.conceal();
            // By their numbers the lists would still tell of those who are hidden now.
            listed.clear();
            shown.stories.listed.clear();
            // The open chat may have been a hidden one: writing into it blindly is not allowed.
            let gone = current.map_or(Ok(false), |c| is_gone(client, c));
            if !matches!(gone, Ok(false)) {
                *current = None;
                client.set_active(None);
            }
            go_on(gone.map(drop))?;
            let shown = client.contacts();
            // Unread, nobody is awaited: one who is hidden now must not open by themselves when shown again.
            awaited.retain(|id| shown.iter().flatten().any(|c| c.id == *id));
            go_on(shown.map(drop).map_err(Into::into))?;
        }
        "/drop-hidden" => {
            if rest != "yes" {
                return Err(ClientError::BadInput.into());
            }
            let all = client.veiled()?;
            let done = client.drop_hidden(&all);
            for id in all {
                if is_gone(client, id)? {
                    shown.forget(id);
                }
            }
            done?;
        }
        "/backup" => {
            save(client, Path::new(rest), |path| client.export_backup(path))?;
            let words = tr(
                "backup saved, without disappearing messages, attachments to be seen once and unsent \
                 recordings. If you lead a channel, make it again after your last post: otherwise its \
                 readers stop receiving new ones after a restore",
            );
            println!("* {words}");
        }
        "/code" => match client.safety_code(chosen()?)? {
            Some(code) => {
                println!("{}", fill(tr("Compare with your contact: {code}"), &[("code", &code)]))
            }
            None => println!("{}", tr("the contact has not replied yet")),
        },
        "/verified" => client.set_verified(chosen()?, on?)?,
        "/photo" | "/photo-once" => {
            let chat = chosen()?;
            let (jpeg, kind) = prepare_photo(&read_most(Path::new(rest), MAX_PICTURE)?)?;
            client.answer_media(chat, None, jpeg, kind, word == "/photo-once")?;
        }
        "/file" => send_file(client, chosen()?, Path::new(rest))?,
        "/get" | "/pause" => {
            let seq = if rest.is_empty() {
                coming(client, shown, chosen()?, word == "/get")?
            } else {
                letter(client, shown, chosen()?, Some(number(rest)? as usize))?
            };
            client.hold_file(chosen()?, seq, word == "/pause")?;
        }
        "/delete" => {
            let seq = letter(client, shown, chosen()?, Some(number(rest)? as usize))?;
            let chat = chosen()?;
            client.remove_message(chat, seq)?;
        }
        "/voice" | "/voice-once" => {
            // Sound without a header: 16 bit, mono, 16 kHz. Recording from a microphone is another program's job.
            let (chat, raw) = (chosen()?, read_most(Path::new(rest), 2 * MAX_SAMPLES)?);
            let (samples, rest) = raw.as_chunks();
            if samples.is_empty() && rest.is_empty() {
                return Err(ClientError::Empty.into());
            }
            if !rest.is_empty() {
                return Err(ClientError::BadInput.into());
            }
            let samples: Vec<i16> = samples.iter().map(|b| i16::from_le_bytes(*b)).collect();
            let (opus, kind) = encode_voice(&samples)?;
            client.answer_media(chat, None, opus, kind, word == "/voice-once")?;
        }
        "/save" => {
            let (blob, path) = rest.split_once(char::is_whitespace).ok_or(ClientError::BadInput)?;
            let blob = blob.parse().map_err(|_| ClientError::BadInput)?;
            if !client.shows_file(blob)? {
                return Err(ClientError::NotFound.into());
            }
            save(client, Path::new(path), |path| client.save_file(blob, path))?;
        }
        "/export" => save(client, Path::new(rest), |path| client.export_file(path))?,
        "/import" => {
            let sum = client.import_file(Path::new(rest))?;
            let words = tr("own received: {own}, to pass on: {carried}");
            let (own, carried) = (sum.own.to_string(), sum.carried.to_string());
            println!("{}", fill(words, &[("own", &own), ("carried", &carried)]));
        }
        "/near" => client.set_offline(on?)?,
        "/share" => client.set_share(on?)?,
        "/words" => {
            let words = client.words(&password()?)?;
            if talks() {
                // Whatever is typed next closes them: see the loop. Waiting here would keep the program from ending.
                first::begin_aside();
                first::list_words(&words)?;
                shown.aside = true;
            } else {
                println!("{}", *words);
            }
        }
        "/terms" => first::read(Paper::Terms),
        "/privacy" => first::read(Paper::Privacy),
        "/duress" => {
            let own = password()?;
            // At once: it may be the former duress password, and that one must not wait for what is typed next.
            client.check_password(&own)?;
            let new = first::secret(rest)?;
            if new.is_empty() {
                return Err(ClientError::BadInput.into());
            }
            client.set_duress(&own, (rest != "off").then_some(&new))?;
        }
        "/status" => {
            println!("{}", status(client.status()));
            if client.has_duress()? {
                println!("{}", tr("a duress password is set"));
            }
            let (rules, (mailbox, direct)) = (client.rules()?, client.addresses()?);
            let mark = |on: bool| if on { "+" } else { "—" };
            let words =
                tr("bridges: {bridges}; only through them: {only}; entry not through: {entry}; \
                 mailbox: {mailbox}; own service: {direct}");
            let values = [
                ("bridges", &*rules.bridges.len().to_string()),
                ("only", mark(rules.only_bridges)),
                ("entry", &show_countries(&rules.avoid_entry)),
                ("mailbox", mark(mailbox.is_some())),
                ("direct", mark(direct)),
            ];
            println!("{}", fill(words, &values));
        }
        "/reconnect" => client.reconnect(),
        "/log" => {
            for (ms, step) in client.journal() {
                // A clock without a time zone: the program has no data of its own about it.
                let s = ms / 1000 % 86_400;
                let text = tr(step.text());
                println!("{:02}:{:02}:{:02} UTC  {text}", s / 3600, s / 60 % 60, s % 60);
            }
        }
        "/bridges" | "/only-bridges" | "/avoid" => {
            let mut rules = client.rules()?;
            match word {
                "/bridges" if rest == "off" => rules.bridges.clear(),
                "/bridges" => {
                    // Far more than the bridges can take: there may be notes between them.
                    let text = read_most(Path::new(rest), 1 << 18)?;
                    let text = String::from_utf8(text).map_err(|_| ClientError::BadInput)?;
                    rules.bridges = parse_bridges(&text)?;
                    let lacking = missing(&rules.bridges).join(", ");
                    if !lacking.is_empty() {
                        let words =
                            tr("the program lyrebird for bridges {bridges} is not installed");
                        println!("! {}", fill(words, &[("bridges", &lacking)]));
                    }
                }
                "/only-bridges" => rules.only_bridges = on?,
                _ if rest.is_empty() => return Err(ClientError::BadInput.into()),
                _ => rules.avoid_entry = parse_countries(if rest == "off" { "" } else { rest })?,
            }
            client.set_rules(rules)?;
        }
        "/mailbox" => {
            let direct = client.addresses()?.1;
            let link = Some(rest).filter(|r| *r != "off");
            if link == Some("") {
                return Err(ClientError::BadInput.into());
            }
            client.set_addresses(link, direct)?;
        }
        "/direct" => {
            let link = client.addresses()?.0;
            client.set_addresses(link.as_ref().map(|l| l.as_str()), on?)?;
        }
        _ if word.starts_with('/') => println!("{}", help()),
        _ => client.send_text(chosen()?, line)?,
    }
    Ok(true)
}

/// The names of the database and of its keys are its own, also of those that are not there yet.
fn save(
    client: &Client,
    path: &Path,
    write: impl FnOnce(&Path) -> Result<(), ClientError>,
) -> Result<(), ClientError> {
    if client.is_own(path) {
        return Err(ClientError::BadInput);
    }
    in_place(path, write)
}

/// Writes a new file and never over another one. It gets its name when it is whole, until then it lies in a folder of
/// its own beside.
fn in_place(
    path: &Path,
    write: impl FnOnce(&Path) -> Result<(), ClientError>,
) -> Result<(), ClientError> {
    if path.file_name().is_none() || path.exists() {
        return Err(ClientError::BadInput);
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    // Its own short name: a long one with something added might not fit where the name itself does.
    let folder = &path.with_file_name(format!("pwnger-{:x}", now.as_nanos()));
    let failed = |e: std::io::Error| match e {
        _ if path.exists() => ClientError::BadInput,
        e if e.kind() == std::io::ErrorKind::NotFound => ClientError::NotFound,
        e => DbError::from(e).into(),
    };
    std::fs::DirBuilder::new().mode(0o700).create(folder).map_err(failed)?;
    let part = folder.join("part");
    let made = write(&part).and_then(|()| {
        renameat_with(CWD, &part, CWD, path, RenameFlags::NOREPLACE).or_else(|e| match e {
            // Not every disk can do that.
            Errno::INVAL | Errno::NOSYS => std::fs::hard_link(&part, path).map_err(failed),
            _ => Err(failed(e.into())),
        })
    });
    let _ = std::fs::remove_file(&part);
    let _ = std::fs::remove_dir(folder);
    if made.is_ok() {
        // Or a power cut might take the new name away. Not every disk can do it, and the file is there anyway.
        let _ = std::fs::File::open(path.with_file_name(".")).and_then(|dir| dir.sync_all());
    }
    made
}

fn send_file(client: &Client, chat: u32, path: &Path) -> Result<(), BoxError> {
    // Asked first: after the file has gone nothing here may look like a failure to send it.
    // Why it cannot be read is said when it is sent.
    let size = std::fs::metadata(path).map_or(0, |about| about.len());
    sending(client, chat, size, || client.send_path(chat, None, path))
}

/// Something of this size goes, and if it is heavy, the person hears how it goes.
fn sending(
    client: &Client,
    chat: u32,
    size: u64,
    send: impl FnOnce() -> Result<(), ClientError>,
) -> Result<(), BoxError> {
    let advised = client.advised(chat)?.into();
    let channel = client.channels()?.iter().any(|c| c.id == chat);
    send()?;
    if size > advised {
        let words = if channel {
            tr(
                "a big file: {size}, we advise up to {advised}. Readers can take it while you are online; \
                /delete removes it only here",
            )
        } else {
            tr(
                "a big file: {size}, we advise up to {advised}. It moves while both of you are online; \
                /delete stops sending it, though it may still arrive",
            )
        };
        let (size, advised) = (megabytes(size), megabytes(advised));
        println!("! {}", fill(words, &[("size", &size), ("advised", &advised)]));
    }
    Ok(())
}

fn megabytes(size: u64) -> String {
    fill(tr("{size} MB"), &[("size", &format!("{:.1}", size as f64 / 1e6))])
}

/// The coordinates and two ways to open them: a map program and a site. We open nothing ourselves.
fn place(spot: &Spot) -> String {
    let (lat, lon) = (f64::from(spot.lat) / 1e7, f64::from(spot.lon) / 1e7);
    let words = tr("place {place}, ±{count} m");
    let place = format!("{lat:.6}, {lon:.6}");
    let words = fill(words, &[("place", &place), ("count", &spot.accuracy.to_string())]);
    format!(
        "[{words}] geo:{lat:.6},{lon:.6} \
         https://www.openstreetmap.org/?mlat={lat:.6}&mlon={lon:.6}"
    )
}

/// What kind of attachment this is.
fn sort(kind: Kind) -> &'static str {
    match kind {
        Kind::Photo { .. } => tr("photo"),
        Kind::Voice { .. } => tr("voice"),
        Kind::Video { .. } => tr("video"),
        Kind::Circle { .. } => tr("video circle"),
        Kind::File => tr("file"),
        Kind::Spot => tr("location"),
        Kind::Sticker { .. } => tr("sticker"),
        Kind::Set { .. } => tr("sticker set"),
    }
}

/// An attachment in brackets: the number is for `/save`.
fn attachment(kind: Kind, blob: u64, size: u32, name: &str, once: bool, mine: bool) -> String {
    let sort = sort(kind);
    if once {
        // Whatever a terminal shows or saves stays there: that would break the sender's wish.
        let words = if mine {
            tr("{kind} to be seen once")
        } else if matches!(kind, Kind::Video { .. } | Kind::Circle { .. }) {
            tr("{kind} to be seen once; only the phone opens it")
        } else {
            tr("{kind} to be seen once; the program with a window opens it")
        };
        return format!("[{}]", fill(words, &[("kind", sort)]));
    }
    match kind {
        Kind::Photo { .. } | Kind::Sticker { .. } | Kind::Spot => format!("[{sort} {blob}]"),
        Kind::Set { count } => {
            let count = fill(tr("stickers: {count}"), &[("count", &count.to_string())]);
            format!("[{sort} {blob}, «{name}», {count}]")
        }
        Kind::Voice { ms } | Kind::Video { ms, .. } | Kind::Circle { ms } => {
            format!(
                "[{sort} {blob}, {}]",
                fill(tr("{count} s"), &[("count", &(ms / 1000).to_string())])
            )
        }
        Kind::File => format!("[{sort} {blob}, «{name}», {}]", megabytes(size.into())),
    }
}

/// How many of the letters printed last can be named by their number.
const ORDER: usize = 10_000;

/// What has been printed already.
#[derive(Default)]
struct Shown {
    /// The words lie over the conversation.
    aside: bool,
    stories: stories::Stories,
    status: HashMap<(u32, u64), MessageStatus>,
    /// How many quarters of the file have been shown already.
    parts: HashMap<(u32, u64), usize>,
    reactions: HashMap<(u32, u64), String>,
    /// The last letter to come. An older one is news only while it is watched: what has left the end of the history
    /// returns to it when something is deleted there.
    last: HashMap<u32, u64>,
    /// The letters in the order they were printed, `true` for those of others. A file is there twice: when it was named
    /// and when it has come.
    order: Vec<((u32, u64), bool)>,
    /// The lists with ticks among them.
    lists: RefCell<Vec<(u32, u64)>>,
    /// The letters whose translation is on the screen, and its language.
    turned: HashMap<(u32, u64), String>,
    /// The pinned letters of a chat in the order `/pinned` printed them.
    pins: RefCell<HashMap<u32, Vec<u64>>>,
    /// The sets of stickers by their numbers.
    sets: RefCell<Vec<msgr_stickers::Source>>,
}

impl Shown {
    /// Forgets what is no longer looked at.
    fn trim(&mut self, chat: u32, left: &HashSet<u64>) {
        let keep = |(c, seq): &(u32, u64)| *c != chat || *seq == 0 || left.contains(seq);
        self.status.retain(|key, _| keep(key));
        self.parts.retain(|key, _| keep(key));
        self.reactions.retain(|key, _| keep(key));
        self.turned.retain(|key, _| keep(key));
        // The numbers on the screen go on counting, however far up the letters have moved.
        self.order.drain(..self.order.len().saturating_sub(ORDER));
        let lists = self.lists.get_mut();
        lists.drain(..lists.len().saturating_sub(ORDER));
    }

    /// What is still to be told about: a file that has not come and a letter that has not reached everybody.
    fn open(&self, chat: u32) -> HashSet<u64> {
        let open = |s: MessageStatus| matches!(s, MessageStatus::Waiting | MessageStatus::Sent);
        let own = self.status.iter().filter(|(_, s)| open(**s)).map(|(key, _)| key);
        let files = self.parts.keys().filter(|(c, seq)| self.pending(*c, *seq));
        own.chain(files).filter(|(c, _)| *c == chat).map(|(_, seq)| *seq).collect()
    }

    /// Whether to look at this letter. `last` is the last one to come when the chat was printed before.
    fn watched(&self, chat: u32, seq: u64, last: u64) -> bool {
        seq > last
            || self.status.contains_key(&(chat, seq))
            || self.parts.contains_key(&(chat, seq))
    }

    /// A file that was named and has not come yet.
    fn pending(&self, chat: u32, seq: u64) -> bool {
        self.parts.contains_key(&(chat, seq)) && !self.status.contains_key(&(chat, seq))
    }

    /// The end is that of what was printed: a late letter stands higher in the chat, and one whose time is over keeps
    /// its place, or its number would mean the neighbour now.
    fn nth(
        &self,
        chat: u32,
        back: Option<usize>,
        here: impl Fn(u64) -> Result<bool, ClientError>,
    ) -> Result<u64, ClientError> {
        let mut left = back.unwrap_or(1).checked_sub(1).ok_or(ClientError::BadInput)?;
        let mut met = HashSet::new();
        for ((of, seq), theirs) in self.order.iter().rev() {
            if *of != chat || back.is_none() && !*theirs || !met.insert(*seq) {
                continue;
            }
            if left == 0 {
                match here(*seq)? {
                    true => return Ok(*seq),
                    false if back.is_some() => break,
                    false => continue,
                }
            }
            left -= 1;
        }
        Err(ClientError::NotFound)
    }

    /// The chat is no more, and its number does not come back.
    fn forget(&mut self, chat: u32) {
        self.status.retain(|(c, _), _| *c != chat);
        self.parts.retain(|(c, _), _| *c != chat);
        self.reactions.retain(|(c, _), _| *c != chat);
        self.turned.retain(|(c, _), _| *c != chat);
        self.order.retain(|((c, _), _)| *c != chat);
        self.lists.get_mut().retain(|(c, _)| *c != chat);
        self.pins.borrow_mut().remove(&chat);
        self.last.remove(&chat);
    }
}

/// "5m", "1h", "2d", "1w" and "off" into seconds.
fn seconds(text: &str) -> Option<u32> {
    if text == "off" {
        return Some(0);
    }
    let (count, unit) = text.split_at_checked(text.len().checked_sub(1)?)?;
    let size = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        "w" => 604_800,
        _ => return None,
    };
    count.parse::<u32>().ok()?.checked_mul(size)
}

fn timer(seconds: u32) -> String {
    match seconds {
        0 => tr("disappearing messages are off").into(),
        _ => fill(tr("disappearing messages: {time}"), &[("time", &span(seconds))]),
    }
}

/// The message a command names: the `back`th from the end, and without a number the last one from others.
fn letter(client: &Client, shown: &Shown, chat: u32, back: Option<usize>) -> Result<u64, BoxError> {
    Ok(shown.nth(chat, back, |seq| client.is_here(chat, seq))?)
}

/// The file that waits for the person or is on its way, the last one of those named on the screen.
fn coming(client: &Client, shown: &Shown, chat: u32, held: bool) -> Result<u64, BoxError> {
    let all = client.arriving(chat)?;
    let fits = |seq| shown.pending(chat, seq) && all.iter().any(|m| m.seq == seq && m.held == held);
    let last = shown.order.iter().rfind(|((of, seq), _)| *of == chat && fits(*seq));
    Ok(last.ok_or(ClientError::NotFound)?.0.1)
}

/// How many letters of this chat wait to be read.
fn unread(client: &Client, chat: u32) -> Result<u32, BoxError> {
    let people = client.contacts()?.into_iter().map(|c| (c.id, c.unread));
    let groups = client.groups()?.into_iter().map(|g| (g.id, g.unread));
    let channels = client.channels()?.into_iter().map(|c| (c.id, c.unread));
    Ok(people.chain(groups).chain(channels).find(|c| c.0 == chat).map_or(0, |c| c.1))
}

/// What a chat is called in the list. A hidden one is not there until its password is typed.
fn name(client: &Client, chat: u32) -> Result<String, BoxError> {
    let person = client.contacts()?.into_iter().find(|c| c.id == chat).map(|c| c.name);
    let group = client.groups()?.into_iter().find(|g| g.id == chat);
    let name = person.or_else(|| group.map(|g| format!("[{}]", g.name)));
    let channel = client.channels()?.into_iter().find(|c| c.id == chat);
    let name = name.or_else(|| channel.map(|c| format!("#{}", title(&c))));
    Ok(name.ok_or(ClientError::NotFound)?)
}

/// Whether there is no such chat, or it is hidden. A database that cannot be read says nothing of that.
fn is_gone(client: &Client, chat: u32) -> Result<bool, BoxError> {
    match name(client, chat) {
        Ok(_) => Ok(false),
        Err(e) if e.downcast_ref() == Some(&ClientError::NotFound) => Ok(true),
        Err(e) => Err(e),
    }
}

/// Other people's text must not command the terminal, and a line of it must not look like a letter
/// from somebody else.
fn plain(text: &str) -> String {
    let turns = |c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let safe = |c: char| if c.is_control() && c != '\n' || turns(c) { '\u{fffd}' } else { c };
    text.replace('\t', " ").chars().map(safe).collect::<String>().replace('\n', "\n    ")
}

/// A letter with its emphasis. The commands to the terminal are ours, those of the letter do not reach it. What is hidden is
/// seen only in an `open` one.
fn painted(text: &Styled, terminal: bool, open: bool) -> String {
    let (mut out, mut now) = (String::new(), 0);
    let words = Zeroizing::new(if open { text.plain() } else { text.veiled() });
    let all = words.chars().zip(text.letters());
    let all = all.map(|(c, (_, style))| (c, if terminal { style } else { 0 }));
    for (c, style) in all.chain([('\0', 0)]) {
        if style != now {
            out += "\u{1b}[0m";
            for (one, code) in [(BOLD, 1), (ITALIC, 3), (UNDERLINE, 4), (STRIKE, 9)] {
                if style & one != 0 {
                    out += &format!("\u{1b}[{code}m");
                }
            }
            now = style;
        }
        if c != '\0' {
            out += &plain(c.encode_utf8(&mut [0; 4]));
        }
    }
    out
}

fn counted(r: &Reacted) -> String {
    format!("{} {}", r.emoji, brief(u32::try_from(r.count).unwrap_or(u32::MAX)))
}

/// A message in one line: for a quote and search results.
fn gist(body: &Body) -> String {
    match body {
        Body::Text(t) => {
            let t = t.veiled();
            let line = t.lines().next().unwrap_or_default();
            let short: String = line.chars().take(60).collect();
            plain(&if short.len() < t.len() { format!("{short}…") } else { short })
        }
        Body::Media { kind, .. } => sort(*kind).into(),
        Body::Spot(_) => tr("place").into(),
        Body::Sticker(sticker) => format!("{} {}", tr("sticker"), sticker.emoji),
        Body::List(list) => {
            let name = Some(&list.title).filter(|t| !t.is_empty()).or(list.points.first());
            format!("{} «{}»", tr("list"), name.map_or(String::new(), |name| plain(name)))
        }
        _ => String::new(),
    }
}

fn show(client: &Client, chat: u32, shown: &mut Shown) -> Result<(), BoxError> {
    // Nothing about a hidden chat, and it does not become read because of that.
    if is_gone(client, chat)? {
        return Ok(());
    }
    let title = name(client, chat)?;
    let group = client.groups()?.iter().any(|g| g.id == chat);
    let group = if group { format!("{title} ") } else { String::new() };
    let name = group.is_empty().then_some(title);
    // Watched until the end, however much is written after it.
    let mut open = shown.open(chat);
    open.extend(client.arriving(chat)?.iter().map(|m| m.seq));
    let mut count = 1000;
    // Everything is marked as read below, so everything unread has to be printed. Other lines may stand between.
    let mut before = None;
    let mut all = loop {
        let all = client.messages(chat, count)?;
        let theirs = all.iter().filter(|m| !m.outgoing && m.body.is_letter()).count();
        // Counted after the page is read: what has come since only makes it longer. The page may be short of those whose
        // time is up, so only one that no longer grows is the whole chat.
        if theirs >= unread(client, chat)? as usize || before == Some(all.len()) {
            break all;
        }
        before = Some(all.len());
        count *= 4;
    };
    let last = all.last().map_or(0, |m| m.seq);
    let page: HashSet<u64> = all.iter().map(|m| m.seq).collect();
    all.splice(..0, client.letters(chat, open.difference(&page).copied())?);
    let numbers: HashSet<u64> = all.iter().map(|m| m.seq).collect();
    let known = numbers.iter().max().copied().unwrap_or(0);
    shown.trim(chat, &numbers);
    let first = !shown.last.contains_key(&chat);
    // The newest may have been deleted since.
    let before = shown.last.get(&chat).copied().unwrap_or(0);
    let watched: HashSet<u64> =
        numbers.iter().copied().filter(|seq| shown.watched(chat, *seq, before)).collect();
    for m in all.into_iter().filter(|m| watched.contains(&m.seq)) {
        // It comes some time after the letter, and the original stays where it is.
        let to = m.translated().and(m.translation.as_ref()).map(|made| made.to.clone());
        let to = to.filter(|to| shown.turned.get(&(chat, m.seq)) != Some(to));
        let turned = to.and_then(|to| {
            shown.turned.insert((chat, m.seq), to);
            tongues::line(&m)
        });
        let Message { seq, status, body, outgoing, from, missed, reactions, .. } = m;
        // If the disk fails here, nothing of this line has been noted yet, and it is printed the next time.
        let pinned = match body {
            // One that was printed already is not looked for: nothing new is told about it.
            Body::Pinned { seq: of, .. } if shown.status.get(&(chat, seq)) != Some(&status) => {
                client.letters(chat, [of])?.pop()
            }
            _ => None,
        };
        let ready = !matches!(body, Body::Media { ready: false, .. });
        let (is_letter, key) = (body.is_letter(), ((chat, seq), !outgoing));
        // A file is reported once all of it is here.
        if !ready && status == MessageStatus::Received {
            let quarter = m.progress.map_or(0, |(here, all)| 4 * here / all.max(1));
            // Five quarters: it waits for the person.
            let quarter = if m.held { 5 } else { quarter };
            let before = shown.parts.insert((chat, seq), quarter);
            let news = before != Some(quarter);
            // A question asked again is the last one on the screen, and `/get` answers the last one. So does `/pause` to one
            // that has just been let go on.
            if before.is_none() || news && (m.held || before == Some(5)) {
                shown.order.push(key);
            }
            if let Body::Media { size, .. } = &body
                && m.held
            {
                if news {
                    // It may have come to another chat than the open one.
                    let words = tr("a big file ({size}) waits for you: /open {chat}, then /get");
                    let (size, chat) = (megabytes(u64::from(*size)), chat.to_string());
                    println!("  … {}", fill(words, &[("size", &size), ("chat", &chat)]));
                }
            } else if news {
                // It moves the numbers of that chat.
                let words = tr("a file is arriving in chat {chat}: {percent} %");
                let (chat, percent) = (chat.to_string(), (25 * quarter).to_string());
                println!("  … {}", fill(words, &[("chat", &chat), ("percent", &percent)]));
            }
            continue;
        }
        // News about those of many readers would never end: `/views` tells of them.
        let mut marks: Vec<_> = if m.post == 0 {
            reactions.iter().map(counted).collect()
        } else {
            reactions.iter().filter(|r| r.mine).map(|r| r.emoji.clone()).collect()
        };
        marks.extend(cards::ticked(&m.ticks));
        let marks = marks.join("  ");
        // The points of a list are not printed again with every tick.
        let short = matches!(body, Body::List(_)).then(|| format!("[{}]", gist(&body)));
        let old = shown.reactions.insert((chat, seq), marks.clone()).unwrap_or_default();
        let printed = shown.status.insert((chat, seq), status);
        if printed.is_none() && is_letter {
            shown.order.push(key);
            shown.lists.get_mut().extend(short.is_some().then_some(key.0));
        }
        let same = printed == Some(status);
        if same && old == marks && turned.is_none() {
            continue;
        }
        let text = match body {
            Body::Text(t) => painted(&t, std::io::stdout().is_terminal(), false),
            Body::Sticker(_) => format!("[{}]", gist(&body)),
            Body::List(list) => cards::list(&list, &m.ticks, false),
            Body::Media { kind, once: true, .. } if m.spent && !outgoing => {
                format!("[{} · {}]", sort(kind), tr("already deleted"))
            }
            Body::Media { kind, blob, size, name, once, .. } => {
                attachment(kind, blob, size, &name, once, outgoing)
            }
            Body::Spot(spot) => place(&spot),
            Body::Joined | Body::Left => {
                let what = match body {
                    Body::Joined => tr("joined the group: {name}"),
                    _ => tr("no longer in the group: {name}"),
                };
                let name = from.map_or_else(String::new, |(_, name)| name);
                println!("* {group}{}", fill(what, &[("name", &name)]));
                continue;
            }
            Body::Called(called) => {
                let who = name.clone().unwrap_or_default();
                let words = tr(
                    "{who} now goes by “{name}”; /open {chat}, then /rename changes the name you see",
                );
                println!(
                    "* {}",
                    fill(words, &[("who", &who), ("name", &called), ("chat", &chat.to_string())])
                );
                continue;
            }
            Body::Pinned { on, .. } => {
                let who = from.map(|(_, name)| name).or_else(|| name.clone());
                let who = who.filter(|_| !outgoing).unwrap_or_else(|| tr("you").into());
                let text = match pinned {
                    // It would not begin to disappear.
                    Some(letter) if letter.fading.is_some_and(|f| f.unseen(&letter)) => "…".into(),
                    Some(letter) => gist(&letter.body),
                    None => tr("the original is gone").into(),
                };
                let what =
                    if on { tr("message pinned: {text}") } else { tr("message unpinned: {text}") };
                println!("* {group}{who}: {}", fill(what, &[("text", &text)]));
                continue;
            }
            Body::Timer(seconds) => {
                let who = from.map(|(_, name)| name).or_else(|| name.clone());
                let who = who.filter(|_| !outgoing).unwrap_or_else(|| tr("you").into());
                println!("* {group}{who}: {}", timer(seconds));
                continue;
            }
        };
        if old != marks {
            let none = match m.post {
                _ if short.is_some() => "☐",
                0 => tr("no reactions"),
                // Of a post only our own one is told here, others may be there still.
                _ => "—",
            };
            let marks = if marks.is_empty() { none } else { &marks };
            println!("  {marks} ← {}", short.as_ref().unwrap_or(&text));
        }
        if same {
            turned.iter().for_each(|line| println!("{line}"));
            continue;
        }
        let text = match &m.story {
            Some(story) if story.reaction => {
                fill(tr("(a reaction to the story) {text}"), &[("text", &text)])
            }
            Some(_) => fill(tr("(about the story) {text}"), &[("text", &text)]),
            None => text,
        };
        let text = match (&m.quote, m.reply) {
            (Some(quote), _) => format!("↪ «{}» {text}", gist(&quote.body)),
            (None, Some(_)) => {
                format!("↪ ({}) {text}", tr("the original is gone"))
            }
            (None, None) => text,
        };
        let from = from.map(|(_, name)| name).or_else(|| name.clone());
        match status {
            MessageStatus::Received => {
                println!("{group}{}: {text}", from.as_deref().unwrap_or("?"));
            }
            MessageStatus::Sent => println!("  ✓ {text}"),
            MessageStatus::Delivered if missed > 0 => {
                let missed = fill(tr("did not get it: {count}"), &[("count", &missed.to_string())]);
                println!("  ✓✓ {text} ({missed})");
            }
            MessageStatus::Delivered => println!("  ✓✓ {text}"),
            MessageStatus::Failed if outgoing => {
                println!("  ✗ {}: {text}", tr("not delivered"));
            }
            MessageStatus::Cancelled => {
                println!("  ✗ {}: {text}", tr("the sender took it back"));
            }
            MessageStatus::Failed => println!("  ✗ {}: {text}", tr("the file did not arrive")),
            // Typed just now, so it is on the screen already. But not if it waits since the last time.
            MessageStatus::Waiting if first => println!("  … {text}"),
            MessageStatus::Waiting => {}
        }
        turned.iter().for_each(|line| println!("{line}"));
    }
    shown.last.insert(chat, known.max(before));
    // Printed means read: disappearing messages start to age.
    let numbers =
        numbers.into_iter().filter(|seq| shown.status.contains_key(&(chat, *seq))).collect();
    Ok(client.mark_read(chat, last, known, &numbers)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use msgr_core::styled::Run;

    #[test]
    fn a_place_opens_in_a_program_and_on_a_site() {
        let line = place(&Spot { lat: -338_567_840, lon: 1_512_152_970, accuracy: 12 });
        for part in ["-33.856784, 151.215297, ±12", "geo:-33.856784,151.215297", "mlon=151.215297"]
        {
            assert!(line.contains(part), "{line}");
        }
    }

    #[test]
    fn a_letter_cannot_command_the_terminal() {
        let sly = plain("да\u{1b}[2J\r\u{9b}1A\u{202e}\nБорис:\tнет 👩\u{200d}💻");
        assert_eq!(sly, "да\u{fffd}[2J\u{fffd}\u{fffd}1A\u{fffd}\n    Борис: нет 👩\u{200d}💻");
        // A letter has lost the commands on its way here, and the emphasis is there only for a terminal.
        assert_eq!(gist(&Body::Text("\u{1b}c\u{202e}".into())), "c\u{fffd}");
        let bold = Run { start: 2, end: 5, style: BOLD | STRIKE };
        let text = Styled::new("a \u{1b}b\nc", &[bold]);
        assert_eq!(painted(&text, true, false), "a \u{1b}[0m\u{1b}[1m\u{1b}[9mb\n    \u{1b}[0mc");
        assert_eq!(painted(&text, false, false), "a b\n    c");
        // What is hidden is not on the screen until it is asked for.
        let hidden = Styled::read("в **два часа** там").hide_marked();
        assert_eq!(painted(&hidden, false, false), "в ▒▒▒ ▒▒▒▒ там");
        assert_eq!(painted(&hidden, false, true), "в два часа там");
        assert_eq!(gist(&Body::Text(hidden)), "в ▒▒▒ ▒▒▒▒ там");
    }

    #[test]
    fn what_has_left_the_history_is_not_printed_again() {
        let mut shown = Shown::default();
        for key in [(1, 0), (1, 5), (1, 6), (2, 5)] {
            shown.status.insert(key, MessageStatus::Received);
            shown.reactions.insert(key, String::new());
            shown.order.push((key, true));
        }
        shown.last.insert(1, 7);
        shown.trim(1, &HashSet::from([6, 7]));
        assert_eq!((shown.status.len(), shown.reactions.len(), shown.order.len()), (3, 3, 4));
        // A letter deleted at the end has brought an old one back into view.
        assert_eq!([5, 6, 8].map(|seq| shown.watched(1, seq, 7)), [false, true, true]);
        shown.forget(1);
        assert_eq!((shown.status.len(), shown.reactions.len(), shown.last.len()), (1, 1, 0));
        assert_eq!(shown.order, [((2, 5), true)]);
    }

    #[test]
    fn a_number_means_what_was_printed() {
        let order = [5, 6, 7, 7].map(|seq| ((1, seq), seq != 6)).to_vec();
        let shown = Shown { order, ..Shown::default() };
        // The last one has disappeared by itself, and nobody was told.
        let nth = |back| shown.nth(1, back, |seq| Ok(seq != 7));
        assert_eq!([Some(2), Some(3), None].map(nth), [Ok(6), Ok(5), Ok(5)]);
        assert_eq!(
            (nth(Some(1)), nth(Some(4))),
            (Err(ClientError::NotFound), Err(ClientError::NotFound))
        );
        assert_eq!(nth(Some(0)), Err(ClientError::BadInput));
    }

    #[test]
    fn what_is_not_over_is_looked_at_wherever_it_stands() {
        let mut shown = Shown::default();
        shown.status.insert((1, 3), MessageStatus::Sent);
        shown.status.insert((1, 4), MessageStatus::Delivered);
        shown.status.insert((2, 5), MessageStatus::Waiting);
        shown.parts.extend([((1, 6), 5), ((1, 7), 4)]);
        shown.status.insert((1, 7), MessageStatus::Received);
        assert_eq!(shown.open(1), HashSet::from([3, 6]));
    }

    #[test]
    fn a_new_file_never_takes_the_place_of_another() {
        let dir = std::env::temp_dir().join(format!("msgr-place-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let to = dir.join("copy");
        let write = |text: &'static str| {
            in_place(&to, |part| Ok(std::fs::write(part, text).map_err(|_| DbError::Io)?))
        };
        write("one").unwrap();
        assert_eq!(write("two").err(), Some(ClientError::BadInput));
        // Somebody else has taken the name while we were writing.
        let late = dir.join("late");
        let made = in_place(&late, |part| {
            std::fs::write(&late, "theirs").map_err(|_| DbError::Io)?;
            Ok(std::fs::write(part, "ours").map_err(|_| DbError::Io)?)
        });
        assert_eq!(made.err(), Some(ClientError::BadInput));
        assert_eq!(std::fs::read(&late).unwrap(), b"theirs");
        assert_eq!(
            (std::fs::read(&to).unwrap(), dir.read_dir().unwrap().count()),
            (b"one".to_vec(), 2)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_one_time_file_gives_no_number_to_save() {
        let photo = Kind::Photo { width: 1, height: 1 };
        assert!(attachment(photo, 77, 5, "", false, false).contains("77"));
        for mine in [true, false] {
            assert!(!attachment(photo, 77, 5, "", true, mine).contains("77"));
        }
        assert!(attachment(Kind::Circle { ms: 5_000 }, 7, 5, "", false, false).contains("7, 5"));
    }
}
