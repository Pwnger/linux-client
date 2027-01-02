//! The first start in a terminal: the same steps as on the phone and in the window, line by line.

use std::io::{ErrorKind, IsTerminal, Write, stdin, stdout};
use std::path::{Path, PathBuf};

use msgr_core::client::{Client, ClientError};
use msgr_core::content::{ABOUT, OWN_NAME};
use msgr_core::identity::Seed;
use msgr_words::first::{Paper, consent, facts, slogan};
use msgr_words::{fill, tr};
use zeroize::Zeroizing;

use crate::{BoxError, done, explain, options, talks};

const STEPS: usize = 5;
const MIN_PASSWORD: usize = 8;
const WIDTH: usize = 76;

/// The emblem of the app, two rows of it in one line of text.
const EMBLEM: [&str; 20] = [
    ".........mm.........",
    ".......mmmmmm.......",
    "....mmmmmmmmmmmm....",
    "...mmmmmmmmmmmmmm...",
    "...mmmmmggggmmmmm...",
    "..mmmmggggggggmmmm..",
    "..mmmggggggggggmmm..",
    ".mmmgggggoogggggmmm.",
    "mmmmggggooooggggmmmm",
    "mmmmgggoooooogggmmmm",
    ".mmmgggoooooogggmmm.",
    ".mmmggggooooggggmmm.",
    ".mmmgggggoogggggmmm.",
    ".mmmggggggggggggmmm.",
    ".mmmmmggggggggmmmmm.",
    "..mmmmmmggggmmmmmm..",
    "....mmmmmmmmmmmm....",
    ".....mmmmmmmmmm.....",
    "......mmmmmmmm......",
    "....................",
];

fn emblem() -> String {
    let color = |c: char| match c {
        'm' => 158,
        'g' => 23,
        _ => 209,
    };
    let mut out = String::new();
    for (i, upper) in EMBLEM.iter().enumerate().step_by(2) {
        let lower = EMBLEM.get(i + 1).copied().unwrap_or_default();
        out += "  ";
        for two in upper.chars().zip(lower.chars()) {
            out += &match two {
                ('.', '.') => " ".to_owned(),
                ('.', c) => format!("\u{1b}[38;5;{}m▄\u{1b}[0m", color(c)),
                (c, '.') => format!("\u{1b}[38;5;{}m▀\u{1b}[0m", color(c)),
                (a, b) => format!("\u{1b}[38;5;{};48;5;{}m▀\u{1b}[0m", color(a), color(b)),
            };
        }
        out.push('\n');
    }
    out
}

/// By words: a terminal cuts them anywhere.
fn wrap(text: &str, indent: usize) -> String {
    let (mut out, mut taken) = (" ".repeat(indent), indent);
    for word in text.split_whitespace() {
        let long = word.chars().count();
        if taken > indent && taken + 1 + long > WIDTH {
            out.push('\n');
            out += &" ".repeat(indent);
            taken = indent;
        } else if taken > indent {
            out.push(' ');
            taken += 1;
        }
        out += word;
        taken += long;
    }
    out
}

fn bold(text: &str) -> String {
    if stdout().is_terminal() { format!("\u{1b}[1m{text}\u{1b}[0m") } else { text.to_owned() }
}

/// How far the way has gone stands above every step.
fn step(number: usize, title: &str) {
    let (gone, left) = ("━".repeat(number * 6), "─".repeat((STEPS - number) * 6));
    println!("\n\u{1b}[36m{gone}\u{1b}[0m{left} {number}/{STEPS}\n\n{}\n", bold(title));
}

fn ask(question: &str) -> Result<Zeroizing<String>, BoxError> {
    print!("{question} ");
    stdout().flush()?;
    answer()
}

/// The end of the input is not an empty answer, nor is a line that broke off before its first word.
pub fn answer() -> Result<Zeroizing<String>, BoxError> {
    let mut line = Zeroizing::new(String::new());
    stdin().read_line(&mut line)?;
    if !line.ends_with('\n') && line.trim().is_empty() {
        println!();
        return Err(std::io::Error::from(ErrorKind::UnexpectedEof).into());
    }
    Ok(Zeroizing::new(line.trim().to_owned()))
}

fn short(question: &str, most: usize) -> Result<Zeroizing<String>, BoxError> {
    loop {
        let line = ask(question)?;
        let now = line.chars().count();
        if now <= most {
            return Ok(line);
        }
        let words = [("count", &*now.to_string()), ("most", &*most.to_string())];
        println!("! {}", fill(tr("{count} characters, the most is {most}"), &words));
    }
}

fn trouble(e: ClientError) {
    println!("! {}", explain(&e.into()));
}

/// The policy or the terms, from the program itself.
pub fn read(paper: Paper) {
    for line in paper.read().lines().filter(|line| !line.trim().is_empty()) {
        let text = line.trim_start_matches('#');
        let text = if text.len() < line.len() { bold(text.trim()) } else { wrap(line, 0) };
        println!("{text}\n");
    }
}

fn accept() -> Result<(), BoxError> {
    println!("{}\n", wrap(consent(), 0));
    loop {
        let words = tr("Type yes to accept and go on, terms or privacy to read them:");
        match ask(words)?.to_lowercase().as_str() {
            "terms" => read(Paper::Terms),
            "privacy" => read(Paper::Privacy),
            answer if answer == "yes" || answer == tr("yes") => return Ok(()),
            _ => {}
        }
    }
}

/// Who comes back with 24 words, and the backup if there is one.
type Back = (Seed, Option<PathBuf>);

/// Asked aside from the very beginning: whoever has the words ready pastes them at once. `wrong` — what has just come of
/// the previous ones, and then a new identity is not an answer.
fn identity(mut wrong: Option<ClientError>) -> Result<Option<Back>, BoxError> {
    let question = match wrong {
        None => {
            tr("A new identity. To restore an old one enter its 24 words, otherwise press Enter:")
        }
        Some(_) => tr("The 24 words of the old identity:"),
    };
    let new = wrong.is_none();
    let seed = aside(|| {
        loop {
            if let Some(e) = wrong.take() {
                trouble(e);
            }
            let words = ask(question)?;
            if new && words.is_empty() {
                return Ok(None);
            }
            match Seed::from_words(&words) {
                Ok(seed) => return Ok(Some(seed)),
                Err(e) => wrong = Some(e.into()),
            }
        }
    })?;
    let Some(seed) = seed else { return Ok(None) };
    loop {
        let copy = ask(tr("The backup file if you have one, otherwise press Enter:"))?;
        if copy.is_empty() {
            return Ok(Some((seed, None)));
        }
        if Path::new(&*copy).is_file() {
            return Ok(Some((seed, Some(PathBuf::from(&*copy)))));
        }
        trouble(ClientError::NotFound);
    }
}

fn new_password() -> Result<Zeroizing<String>, BoxError> {
    if let Ok(password) = std::env::var("MSGR_PASSWORD") {
        return Ok(Zeroizing::new(password));
    }
    loop {
        let password = Zeroizing::new(rpassword::prompt_password(tr("New password: "))?);
        if password.chars().count() < MIN_PASSWORD {
            println!("! {}", tr("At least 8 characters are needed"));
            continue;
        }
        if *password == *Zeroizing::new(rpassword::prompt_password(tr("Once more: "))?) {
            return Ok(password);
        }
        println!("! {}", tr("Passwords do not match"));
    }
}

/// The password after a command or, if a person has not put it there, one typed twice and unseen.
pub fn secret(rest: &str) -> Result<Zeroizing<String>, BoxError> {
    if !rest.is_empty() || !talks() {
        return Ok(Zeroizing::new(rest.to_owned()));
    }
    let password = Zeroizing::new(rpassword::prompt_password(tr("New password: "))?);
    if *password != *Zeroizing::new(rpassword::prompt_password(tr("Once more: "))?) {
        return Err(tr("Passwords do not match").into());
    }
    Ok(password)
}

/// What a person looks for may be the password of a hidden chat: without it after the command they type it unseen.
pub fn unseen(rest: &str) -> Result<Zeroizing<String>, BoxError> {
    if !rest.is_empty() || !talks() {
        return Ok(Zeroizing::new(rest.to_owned()));
    }
    Ok(Zeroizing::new(rpassword::prompt_password(tr("Password or words: "))?))
}

/// The 24 words are on a screen of their own, so that they do not stay in what the terminal remembers.
pub fn aside<T>(run: impl FnOnce() -> Result<T, BoxError>) -> Result<T, BoxError> {
    begin_aside();
    let done = run();
    end_aside()?;
    done
}

pub fn begin_aside() {
    // Wiped by hand as well: some terminals have no second screen.
    print!("\u{1b}[?1049h\u{1b}[H\u{1b}[J");
}

pub fn end_aside() -> std::io::Result<()> {
    print!("\u{1b}[H\u{1b}[J\u{1b}[?1049l");
    stdout().flush()
}

/// The words and the request to press Enter, without waiting for it.
pub fn list_words(words: &str) -> std::io::Result<()> {
    let about = tr("Write the words down on paper, in order. Whoever knows them can pose as you. \
                    Nobody can recover lost words.");
    println!("{}\n", wrap(about, 0));
    let left = words.split(' ').zip(1..);
    for ((a, i), (b, j)) in left.clone().zip(left.skip(12)) {
        println!("  {i:2}. {a:<12} {j:2}. {b}");
    }
    print!("\n{} ", tr("Press Enter when they are written down:"));
    stdout().flush()
}

pub fn start(path: &Path) -> Result<Client, BoxError> {
    // Better now than after all the questions.
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::metadata(dir)?;
    }
    step(1, "Pwnger");
    // In the corner of the emblem.
    let logo = emblem().replacen('\n', "\u{1b}[30;48;5;158m Beta \u{1b}[0m\n", 1);
    println!("{logo}\n{}", bold(slogan()));
    println!("{}", tr("No phone, no e-mail. Keys are created here and stay here."));

    step(2, tr("What awaits you"));
    for (good, title, about) in facts() {
        let sign = if good { "\u{1b}[32m+\u{1b}[0m" } else { "\u{1b}[33m−\u{1b}[0m" };
        println!("{sign} {}\n{}", bold(title), wrap(about, 2));
    }
    println!();
    accept()?;
    println!();
    let mut back = identity(None)?;

    let mut me = None;
    if back.is_none() {
        step(3, tr("Tell about yourself"));
        let about =
            tr("Only your contacts see this. Every field may stay empty, and all of it can be \
                        changed later: /name, /about, and /face for a photo.");
        println!("{}\n", wrap(about, 0));
        let name = short(tr("Your name, up to 16 characters:"), OWN_NAME)?;
        me = Some((name, short(tr("A line about yourself, up to 64 characters:"), ABOUT)?));
    }

    step(4, tr("New password"));
    let about =
        tr("It opens the messages on this device. If you forget it, nobody can bring it back.");
    println!("{}\n", wrap(about, 0));
    let password = new_password()?;
    let client = loop {
        let made = match &back {
            Some((seed, Some(copy))) => Client::restore(path, &password, seed, copy, options()),
            Some((seed, None)) => Client::create(path, &password, seed, options()),
            None => {
                let seed = Seed::generate().map_err(ClientError::from)?;
                Client::create(path, &password, &seed, options())
            }
        };
        match made {
            // Another file or somebody else's words: only this is asked again. No answer helps a full disk.
            Err(e @ (ClientError::BadBackup | ClientError::NotFound)) if back.is_some() => {
                back = identity(Some(e))?;
            }
            made => break made?,
        }
    };
    if let Some((name, about)) = me {
        // The identity is there already, and these can be set again.
        if let Err(e) = client.set_name(&name).and_then(|()| client.set_about(&about)) {
            trouble(e);
        }
    }
    if back.is_none() {
        let words = client.words(&password)?;
        aside(|| {
            step(STEPS, tr("24 words"));
            list_words(&words)?;
            answer().map(drop)
        })?;
    }
    done(matches!(back, Some((_, Some(_)))));
    println!(
        "{}",
        tr("/invite makes a link for your first contact, /help shows all the commands.")
    );
    Ok(client)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_break_between_words() {
        let text = "слово ".repeat(40);
        assert!(wrap(&text, 2).lines().all(|l| l.starts_with("  с") && l.chars().count() <= WIDTH));
        assert_eq!(wrap("a  b", 0), "a b");
        assert_eq!(wrap(&"x".repeat(100), 2).lines().count(), 1, "nothing to break");
    }

    #[test]
    fn the_emblem_is_a_square() {
        assert!(EMBLEM.iter().all(|row| row.chars().count() == EMBLEM.len()));
        assert_eq!(emblem().lines().count(), EMBLEM.len() / 2);
    }
}
