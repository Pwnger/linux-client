//! Real pwnger-cli processes: an invitation and a chat through files and through the test network.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

struct Console {
    process: Child,
    input: ChildStdin,
    output: Receiver<String>,
    seen: Vec<String>,
}

impl Console {
    fn start(dir: &Path, args: &[&str]) -> Self {
        Self::speak(dir, args, "ru_RU.UTF-8")
    }

    fn speak(dir: &Path, args: &[&str], language: &str) -> Self {
        let mut process = Command::new(env!("CARGO_BIN_EXE_pwnger-cli"))
            .args(args)
            .current_dir(dir)
            .env("MSGR_PASSWORD", "стенд")
            .env("MSGR_LAB", dir.join("net"))
            .env("LC_ALL", language)
            // No lyrebird, so no built-in bridges: the answers do not depend on the computer.
            .env("PATH", "")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, output) = channel();
        let stdout = BufReader::new(process.stdout.take().unwrap());
        std::thread::spawn(move || {
            stdout.lines().map_while(Result::ok).for_each(|l| drop(tx.send(l)));
        });
        Self { input: process.stdin.take().unwrap(), process, output, seen: Vec::new() }
    }

    fn say(&mut self, line: &str) {
        writeln!(self.input, "{line}").unwrap();
    }

    /// Waits for a line with this text and returns it. The others stay for later checks.
    fn hear(&mut self, text: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(at) = self.seen.iter().position(|l| l.contains(text)) {
                return self.seen.remove(at);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match self.output.recv_timeout(left) {
                Ok(line) => self.seen.push(line),
                Err(_) => panic!("no line `{text}`, got: {:?}", self.seen),
            }
        }
    }

    fn quit(mut self) {
        self.say("/quit");
        assert!(self.process.wait().unwrap().success());
    }
}

/// The program as a person sees it: with a terminal at both ends.
struct Terminal {
    process: Child,
    input: ChildStdin,
    output: Receiver<Vec<u8>>,
    all: Vec<u8>,
}

impl Terminal {
    fn start(dir: &Path) -> Self {
        let program = env!("CARGO_BIN_EXE_pwnger-cli");
        let mut process = Command::new("/usr/bin/script")
            .args(["-qec", &format!("{program} me.db"), "/dev/null"])
            .current_dir(dir)
            .env_remove("MSGR_PASSWORD")
            .env("MSGR_LAB", dir.join("net"))
            .env("LC_ALL", "en_US.UTF-8")
            .env("SHELL", "/bin/sh")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, output) = channel();
        let mut stdout = process.stdout.take().unwrap();
        std::thread::spawn(move || {
            let mut part = [0; 4096];
            while let Ok(n @ 1..) = stdout.read(&mut part) {
                drop(tx.send(part[..n].to_vec()));
            }
        });
        Self { input: process.stdin.take().unwrap(), process, output, all: Vec::new() }
    }

    /// Waits for a question and answers it; gives what was printed since the last one.
    fn answer(&mut self, question: &str, line: &str) -> String {
        let text = self.asks(question);
        writeln!(self.input, "{line}").unwrap();
        text
    }

    fn asks(&mut self, question: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let text = String::from_utf8_lossy(&self.all).into_owned();
            if text.contains(question) {
                self.all.clear();
                // The echo goes off only after the question is there, and nobody answers faster than that.
                std::thread::sleep(Duration::from_millis(150));
                return text;
            }
            match self.output.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(part) => self.all.extend(part),
                Err(_) => panic!("not asked `{question}`, got: {text}"),
            }
        }
    }
}

const ASIDE: &str = "\u{1b}[?1049h";
const BACK: &str = "\u{1b}[?1049l";

/// A new user goes through all the steps, with the mistakes people make.
#[test]
fn the_first_start_in_a_terminal() {
    let dir = place("first", true);
    let mut me = Terminal::start(&dir);
    let text = me.answer("privacy to read them:", "what");
    assert!(text.contains(" 1/5") && text.contains(" 2/5") && text.contains("Slower than usual"));
    me.answer("privacy to read them:", "terms");
    assert!(me.answer("privacy to read them:", "yes").contains("GNU AGPL"));
    assert!(me.answer("otherwise press Enter:", "not the words").contains(ASIDE));
    assert!(me.answer("otherwise press Enter:", "").contains("! "));
    let text = me.answer("up to 16 characters:", "Someone with a long name");
    assert!(text.contains(" 3/5") && text.contains(BACK));
    assert!(me.answer("up to 16 characters:", "Anna").contains("24 characters, the most is 16"));
    me.answer("up to 64 characters:", "I like silence");
    // No word of the 24: those are on the screen.
    let mut said = me.answer("New password:", "sh0rt");
    assert!(said.contains(" 4/5"));
    said += &me.answer("New password:", "long enough");
    assert!(said.contains("At least 8"));
    said += &me.answer("Once more:", "long enouhg");
    said += &me.answer("New password:", "long enough");
    assert!(said.contains("do not match"));
    said += &me.answer("Once more:", "long enough");
    let text = me.answer("written down:", "");
    let words = text
        .split_whitespace()
        .filter(|w| w.len() > 2 && w.bytes().all(|b| b.is_ascii_lowercase()));
    assert!(text.contains(" 5/5") && text.contains("24. ") && words.count() >= 24);
    said += &text;
    assert!(
        !said.contains("sh0rt") && !said.contains("long enou"),
        "the password is on the screen"
    );
    let text = me.answer("/help shows all the commands", "/about");
    assert!(text.contains(BACK));
    // The words are aside later as well, and a password without which the command came is not seen.
    assert!(me.answer("I like silence", "/words").contains("Anna"));
    // It is asked for every time: the program does not keep it.
    me.answer("Database password:", "somebody else's");
    me.answer("! Wrong password", "/words");
    me.answer("Database password:", "long enough");
    let text = me.answer("written down:", "");
    assert!(text.contains(ASIDE) && text.contains("24. "));
    // The terminal cuts it in the middle of a letter, and the chat stays open.
    me.answer(BACK, "/channel News");
    me.answer("your channel", &"я".repeat(2500));
    me.answer("! nothing was sent", "/link");
    me.answer("msgrch:", "/duress");
    me.answer("Database password:", "long enough");
    me.answer("New password:", "under pressure");
    assert!(!me.answer("Once more:", "under presure").contains("under"));
    assert!(!me.answer("do not match", "/duress").contains("under"));
    me.answer("Database password:", "long enough");
    me.answer("New password:", "under pressure");
    me.answer("Once more:", "under pressure");
    me.input.write_all(b"/words\n").unwrap();
    me.answer("Database password:", "under pressure");
    assert!(!me.process.wait().unwrap().success(), "nothing is left to talk to");
}

#[test]
fn a_flag_is_not_a_database() {
    let dir = std::env::temp_dir().join(format!("msgr-flags-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (flag, answer) in [
        ("--version", concat!("pwnger-cli ", env!("CARGO_PKG_VERSION"))),
        ("-V", "pwnger-cli "),
        ("--help", "/invite [name]"),
        ("-h", "/invite [name]"),
    ] {
        let mut run = Command::new(env!("CARGO_BIN_EXE_pwnger-cli"));
        run.arg(flag).current_dir(&dir).env("MSGR_PASSWORD", "стенд").env("LC_ALL", "C.UTF-8");
        let out = run.stdin(Stdio::null()).output().unwrap();
        assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains(answer));
    }
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "a database named like a flag");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_old_identity_in_a_terminal() {
    let dir = place("old", true);
    let mut old = Console::start(&dir, &["old.db"]);
    old.say("");
    old.say("/name Anna");
    old.say("/backup old.msgrbak");
    old.say("/words");
    old.say("/status");
    old.hear("мостов");
    let words = old.seen.iter().find(|line| line.split(' ').count() == 24).unwrap().clone();
    drop(old);
    std::fs::write(dir.join("other.msgrbak"), [7; 100_000]).unwrap();

    let mut me = Terminal::start(&dir);
    me.answer("privacy to read them:", "yes");
    // On a screen of their own: the one that is remembered must not have them.
    assert!(me.answer("enter its 24 words", &words).contains(ASIDE));
    assert!(me.answer("The backup file", "nothing").contains(BACK));
    assert!(me.answer("The backup file", "other.msgrbak").contains("! "));
    me.answer("New password:", "long enough");
    me.answer("Once more:", "long enough");
    let text = me.answer("of the old identity:", &words);
    assert!(text.contains(ASIDE) && text.contains("! "), "why it is asked again: {text}");
    me.answer("The backup file", "old.msgrbak");
    me.answer("erase the database on the old device", "/name");
    me.answer("Anna", "/quit");
    assert!(me.process.wait().unwrap().success());
    // While the words are on the screen, the program still can be ended.
    let mut me = Terminal::start(&dir);
    me.answer("Database password:", "long enough");
    me.input.write_all(b"/words\n").unwrap();
    me.answer("Database password:", "long enough");
    me.asks("written down:");
    me.input.write_all(b"\x03").unwrap();
    me.asks(BACK);
    assert!(!me.process.wait().unwrap().success());
}

/// What comes while the password for the words is being typed waits until they are off the screen.
#[test]
fn news_waits_for_the_words() {
    let dir = place("aside", false);
    let mut b = Console::start(&dir, &["b.db"]);
    b.say("");
    b.say("/invite Анна");
    let link = b.hear("msgr:2:");
    let mut me = Terminal::start(&dir);
    me.answer("privacy to read them:", "yes");
    me.answer("otherwise press Enter:", "");
    me.answer("up to 16 characters:", "");
    me.answer("up to 64 characters:", "");
    me.answer("New password:", "long enough");
    me.answer("Once more:", "long enough");
    me.answer("written down:", "");
    me.answer("/help shows all the commands", &format!("/join {link} Boris"));
    b.hear("Анна");
    b.say("first");
    me.answer("Boris: first", "/words");
    me.asks("Database password:");
    b.say("second");
    b.hear("✓✓ second");
    writeln!(me.input, "long enough").unwrap();
    me.answer("written down:", "");
    let text = me.asks("Boris: second");
    let (words, letter) = (text.find(BACK).unwrap(), text.find("second").unwrap());
    assert!(words < letter, "over the words: {text}");
}

/// `from` writes a bundle to a file, `to` reads it.
fn carry(from: &mut Console, to: &mut Console, name: &str) {
    from.say(&format!("/export {name}"));
    from.say("/status");
    from.hear("мостов");
    to.say(&format!("/import {name}"));
    to.hear("принято своих");
}

/// A directory with a network in it. With `cut` nobody has internet.
fn place(name: &str, cut: bool) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("msgr-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("net")).unwrap();
    if cut {
        std::fs::write(dir.join("net/cut"), "").unwrap();
    }
    dir
}

#[test]
fn two_processes_talk_by_files() {
    let dir = place("files", true);
    let mut a = Console::start(&dir, &["a.db"]);
    a.say("");
    a.hear("Готово");
    a.hear("интернета нет");
    let mut b = Console::start(&dir, &["b.db"]);
    // Whole lines: whoever waits for the question before answering must get it.
    b.hear("24 слова");
    b.say("");
    b.hear("Готово");

    a.say("/invite Борис");
    let link = a.hear("msgr:2:");
    b.say(&format!("/join {link} Анна"));
    b.say("/list");
    b.hear("ждём ответа");
    b.say("/open 1");
    b.say("/code");
    b.hear("ещё не ответил");
    for i in 0..3 {
        carry(&mut a, &mut b, &format!("ab{i}"));
        carry(&mut b, &mut a, &format!("ba{i}"));
    }
    a.hear("знакомы: Борис");
    b.hear("знакомы: Анна");
    a.say("/code");
    b.say("/code");
    assert_eq!(a.hear("Сверьте"), b.hear("Сверьте"));

    a.say("привет из консоли");
    carry(&mut a, &mut b, "text");
    b.hear("Анна: привет из консоли");
    carry(&mut b, &mut a, "receipt");
    a.hear("✓✓ привет из консоли");

    for (wrong, answer) in
        [("/что", "/invite"), ("/join x", "!"), ("/open x", "!"), ("/import нет", "!")]
    {
        a.say(wrong);
        a.hear(answer);
    }
    a.say("/words");
    a.say("/duress");
    a.hear("! Не удалось распознать");
    a.say("/duress стенд");
    a.hear("должны различаться");
    a.say("/duress лишний");
    a.say("/duress off");
    a.say("/share on");
    a.say("/status");
    a.hear("делимся интернетом: да");
    let latin = |w: &str| w.bytes().all(|b| b.is_ascii_lowercase());
    let is_words = |l: &&String| l.split(' ').count() == 24 && l.split(' ').all(latin);
    let words = a.seen.iter().find(is_words).unwrap().clone();
    a.quit();
    b.quit();

    // A second run opens the same database, and the words restore the same identity.
    let mut a = Console::start(&dir, &["a.db"]);
    a.say("/list");
    a.hear("1: Борис");
    a.say("/duress под принуждением");
    a.say("/status");
    a.hear("пароль под принуждением задан");
    std::fs::write(dir.join("net/cut"), "").unwrap();
    a.say("/open 1");
    a.say("ещё не ушло");
    a.quit();
    // What waits since the last time is shown like the rest.
    let mut a = Console::start(&dir, &["a.db"]);
    a.say("/open 1");
    a.hear("… ещё не ушло");
    a.quit();
    std::fs::remove_file(dir.join("net/cut")).unwrap();
    // This password opens an empty database, and the real one no longer fits. The old file is erased when the program ends.
    let old = BufReader::new(File::open(dir.join("a.db")).unwrap());
    let by = |password: &str| {
        let mut run = Command::new(env!("CARGO_BIN_EXE_pwnger-cli"));
        run.arg(dir.join("a.db")).env("MSGR_PASSWORD", password).env("LC_ALL", "ru_RU.UTF-8");
        run.env("MSGR_LAB", dir.join("net")).stdin(Stdio::null()).output().unwrap()
    };
    assert!(by("под принуждением").status.success());
    assert!(old.bytes().all(|b| b.unwrap() == 0));
    assert!(String::from_utf8(by("стенд").stderr).unwrap().contains("Неверный пароль"));
    let mut c = Console::start(&dir, &["c.db"]);
    c.say(&words);
    c.say("");
    c.hear("Готово");
    c.say("/words");
    assert_eq!(c.hear(&words), words);
    drop(c.input);
    assert!(c.process.wait().unwrap().success(), "end of input is a normal exit");

    // A wrong password is a clear error in the person's language, not a crash.
    for (language, text) in [("ru_RU.UTF-8", "Неверный пароль"), ("C", "Wrong password")]
    {
        let mut wrong = Command::new(env!("CARGO_BIN_EXE_pwnger-cli"));
        wrong.arg(dir.join("a.db")).env("MSGR_PASSWORD", "не тот").env("LC_ALL", language);
        let out = wrong.output().unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8(out.stderr).unwrap().contains(text));
    }
    // Told to end by the system, it ends by itself, though it is waiting for a line.
    let mut c = Console::start(&dir, &["c.db"]);
    c.say("/words");
    c.hear(&words);
    // No dumps, and nobody else looks into it: what is closed belongs to root.
    let about = PathBuf::from(format!("/proc/{}", c.process.id()));
    let limits = std::fs::read_to_string(about.join("limits")).unwrap();
    let dumps = limits.lines().find(|line| line.starts_with("Max core file size")).unwrap();
    assert_eq!(dumps.split_whitespace().skip(4).take(2).collect::<Vec<_>>(), ["0", "0"]);
    assert_eq!(std::fs::metadata(about.join("mem")).unwrap().uid(), 0);
    let id = rustix::process::Pid::from_child(&c.process);
    rustix::process::kill_process(id, rustix::process::Signal::TERM).unwrap();
    assert_eq!(c.process.wait().unwrap().code(), Some(130));

    // The account is deleted only after the "yes", and with what was set aside before it.
    std::fs::write(dir.join("c.db.old1"), "earlier").unwrap();
    let mut c = Console::start(&dir, &["c.db"]);
    c.say("/delete-account");
    c.hear("!");
    c.say("/delete-account yes");
    c.hear("Удалено");
    assert!(c.process.wait().unwrap().success());
    assert!(!dir.join("c.db").exists() && !dir.join("c.db.old1").exists());
    assert!(dir.join("a.db").exists(), "somebody else's database is gone");
    let help = Command::new(env!("CARGO_BIN_EXE_pwnger-cli")).output().unwrap();
    assert!(String::from_utf8(help.stdout).unwrap().contains("/invite"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn two_processes_talk_through_the_network() {
    let dir = place("net", false);
    let mut a = Console::speak(&dir, &["a.db"], "en_US.UTF-8");
    a.say("");
    a.hear("Done");
    a.hear("online through Tor");
    let mut b = Console::start(&dir, &["b.db"]);
    b.say("");
    b.hear("Готово");
    a.say("/invite Boris");
    let link = a.hear("msgr:2:");
    b.say(&format!("/join {link} Анна"));
    a.hear("connected: Boris");
    b.hear("знакомы: Анна");
    a.say("hello");
    b.hear("Анна: hello");
    a.hear("✓✓ hello");
    b.say("/list");
    b.hear("на связи");

    b.say("/react 👍");
    a.hear("👍 1 ← hello");
    b.hear("👍 1 ← hello");
    b.say("/react off 1");
    a.hear("no reactions ← hello");
    a.say("/react 👍 9");
    a.hear("! Not found");
    a.say("/react hi 1");
    a.hear("!");
    a.say("/timer 1h");
    a.hear("* you: disappearing messages: 1 h");
    b.hear("* Анна: исчезающие сообщения: 1 ч");
    b.say("/timer");
    b.hear("исчезающие сообщения: 1 ч");
    for wrong in ["/timer 1", "/timer h", "/timer 5s", "/timer 99999999w", "/timer день"] {
        b.say(wrong);
        b.hear("!");
    }
    b.say("/timer off");
    a.hear("* Boris: disappearing messages are off");

    // A reply carries a quote, the search sees all but the hidden, and the hidden stays silent.
    b.say("/reply 1 hello yourself");
    a.hear("Boris: ↪ «hello» hello yourself");
    b.hear("✓✓ ↪ «hello» hello yourself");
    for wrong in ["/reply 9 x", "/reply x y", "/reply 1", "/hide мало", "/drop-hidden", "/backup"]
    {
        b.say(wrong);
        b.hear("!");
    }
    b.say("/find YOURSELF");
    b.hear("Анна (1): вы: hello yourself");
    b.say("/pin on");
    b.say("/list");
    b.hear("^ 1: Анна");
    b.say("/hide тихий омут");
    b.say("в никуда");
    b.hear("! чат не открыт");
    a.say("are you there?");
    a.hear("✓✓ are you there?");
    b.say("/find there");
    b.hear("ничего не нашлось");
    assert!(
        !b.seen.iter().any(|l| l.contains("are you")),
        "the hidden one was printed: {:?}",
        b.seen
    );
    b.say("/find тихий омут");
    b.hear("скрытые беседы видны");
    b.say("/list");
    b.hear("(скрытая)");
    b.say("/open 1");
    b.say("/conceal");
    b.say("вслепую");
    b.hear("! чат не открыт");
    b.say("/find тихий омут");
    b.say("/open 1");
    b.say("/hide off");
    a.say("again");
    b.hear("Анна: are you there?");
    b.hear("Анна: again");

    // Photos and voice arrive whole, someone else's file is not overwritten.
    let picture = image::RgbImage::from_fn(300, 200, |x, y| image::Rgb([x as u8, y as u8, 90]));
    picture.save(dir.join("p.png")).unwrap();
    a.say("/photo p.png");
    let line = b.hear("[фото ");
    let number = line.rsplit(' ').next().unwrap().trim_end_matches(']').to_owned();
    b.say(&format!("/save {number} got.jpg"));
    b.say(&format!("/save {number} got.jpg"));
    b.hear("!");
    let got = image::ImageReader::open(dir.join("got.jpg")).unwrap().decode().unwrap();
    assert_eq!((got.width(), got.height()), (300, 200));
    let tone: Vec<u8> = (0..32_000i32).flat_map(|i| ((i % 90 * 90) as i16).to_le_bytes()).collect();
    std::fs::write(dir.join("v.raw"), tone).unwrap();
    b.say("/voice v.raw");
    a.hear("[voice ");
    for (sound, wrong) in [(&[][..], "! Файл пуст"), (&[7][..], "! Не удалось распознать")]
    {
        std::fs::write(dir.join("odd.raw"), sound).unwrap();
        b.say("/voice odd.raw");
        b.hear(wrong);
    }

    // Any file as it is; a one-time photo cannot be saved here; a big file waits and can be taken back.
    std::fs::write(dir.join("отчёт.pdf"), [7; 300_000]).unwrap();
    a.say("/file отчёт.pdf");
    let line = b.hear("«отчёт.pdf», 0.3 МБ]");
    let number = line.split("[файл ").nth(1).unwrap().split(',').next().unwrap().to_owned();
    b.say(&format!("/save {number} got.pdf"));
    b.say("/file нет.pdf");
    b.hear("! Не найдено");
    assert_eq!(std::fs::read(dir.join("got.pdf")).unwrap(), [7; 300_000]);
    // A hidden chat cannot be reached by numbers either: its own or that of a file.
    b.say("/hide тихий омут");
    let save = format!("/save {number} again.pdf");
    for by_number in ["/open 1", "/remove 1 yes", &save] {
        b.say(by_number);
        b.hear("! Не найдено");
    }
    assert!(!dir.join("again.pdf").exists());
    b.say("/find тихий омут");
    b.say("/open 1");
    b.say("/hide off");
    a.say("/photo-once p.png");
    b.hear("[фото на один раз; откроет программа с окном]");
    a.hear("✓✓ [photo to be seen once]");
    a.say("/voice-once v.raw");
    b.hear("[голос на один раз");
    std::fs::write(dir.join("big.bin"), vec![1; 17 << 20]).unwrap();
    a.say("/file big.bin");
    b.hear("большой файл (17.8 МБ) ждёт вашего согласия: /open 1, затем /get");
    // Without a network it cannot arrive before we put it off.
    std::fs::write(dir.join("net/cut"), "").unwrap();
    b.seen.clear();
    b.say("/get");
    b.hear("файл загружается в чат 1: 0 %");
    b.say("/pause 1");
    b.hear("большой файл (");
    std::fs::remove_file(dir.join("net/cut")).unwrap();
    std::fs::write(dir.join("other.bin"), vec![2; 18 << 20]).unwrap();
    a.say("/file other.bin");
    b.hear("большой файл (18.9 МБ)");
    std::fs::write(dir.join("net/cut"), "").unwrap();
    b.seen.clear();
    // The first `/get` takes the last one. The one let go on after it is the one to put off.
    b.say("/get");
    b.hear("файл загружается в чат 1: 0 %");
    b.seen.clear();
    b.say("/get");
    b.hear("файл загружается в чат 1: 0 %");
    b.seen.clear();
    b.say("/pause");
    b.hear("большой файл (17.8 МБ)");
    std::fs::remove_file(dir.join("net/cut")).unwrap();
    a.say("/delete 1");
    b.hear("✗ отправитель передумал: [файл ");
    // A number goes on meaning what it meant on the screen.
    a.say("/delete 1");
    a.hear("! ");
    a.say("/delete 2");
    b.hear("✗ отправитель передумал: [файл ");
    b.say("/delete 1");
    b.say("/delete x");
    b.hear("! Не удалось распознать");

    // Network settings: shown in /status, errors are explained, and so is a missing program.
    let bridge = "192.0.2.1:443 0123456789ABCDEF0123456789ABCDEF01234567";
    std::fs::write(dir.join("plain.txt"), format!("{bridge}\n")).unwrap();
    std::fs::write(dir.join("masked.txt"), format!("obfs9 {bridge}\n")).unwrap();
    a.say("/bridges masked.txt");
    a.hear("the program lyrebird for bridges obfs9 is not installed");
    for line in ["/bridges plain.txt", "/only-bridges on", "/avoid ru by"] {
        a.say(line);
    }
    a.say("/status");
    a.hear("bridges: 1; only through them: +; entry not through: BY, RU;");
    for (wrong, answer) in [
        ("/bridges p.png", "Not recognized"),
        ("/bridges got.none", "Not found"),
        ("/avoid Russia", "Not recognized"),
        ("/avoid", "Not recognized"),
        ("/mailbox", "Not recognized"),
        ("/mailbox msgrbox:1:x", "Not recognized"),
        ("/direct off", "needs a mailbox"),
        ("/near maybe", "Not recognized"),
        ("/help", "/invite"),
    ] {
        a.say(wrong);
        a.hear(answer);
    }
    a.say("/bridges off");
    a.hear("Add bridges first");
    a.say("/only-bridges off");
    a.say("/bridges off");
    a.say("/mailbox off");
    a.say("/direct on");
    a.say("/reconnect");
    a.say("/log");
    a.hear("UTC  Starting over at your request");
    a.say("/avoid off");
    a.say("/status");
    a.hear("bridges: 0; only through them: —; entry not through: ;");

    // The copy brings the messages back under a new password, but only a whole one and with its own words.
    a.say("/words");
    let latin = |w: &str| w.bytes().all(|b| b.is_ascii_lowercase());
    a.say("/status");
    a.hear("bridges: 0");
    let words = a.seen.iter().find(|l| l.split(' ').count() == 24 && l.split(' ').all(latin));
    let words = words.unwrap().clone();
    a.say("/backup copy.msgrbak");
    a.hear("backup saved");
    a.say("/backup copy.msgrbak");
    a.hear("! Not recognized");
    // Nothing is left behind by one that did not work out.
    a.say("/backup nowhere/copy.msgrbak");
    a.hear("! ");
    let names = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name());
    let copies = names.filter(|n| n.to_string_lossy().starts_with("copy.msgrbak"));
    assert_eq!(copies.count(), 1, "no parts are left");
    let whole = std::fs::read(dir.join("copy.msgrbak")).unwrap();
    std::fs::write(dir.join("cut.msgrbak"), &whole[..whole.len() - 1]).unwrap();
    let mut c = Console::speak(&dir, &["cut.db"], "en_US.UTF-8");
    c.say(&words);
    c.say("cut.msgrbak");
    assert!(!c.process.wait().unwrap().success() && !dir.join("cut.db").exists());
    let mut c = Console::speak(&dir, &["again.db"], "en_US.UTF-8");
    c.say(&words);
    c.say("copy.msgrbak");
    c.hear("erase the database on the old device");
    c.hear("Done");
    c.say("/find yourself");
    c.hear("Boris (1): hello yourself");
    c.quit();

    // A contact: the mark about the code, the name, removal.
    a.say("/verified on");
    a.say("/rename Bob");
    a.say("/list");
    a.hear("1: Bob");
    a.say("/remove 1");
    a.say("nobody listens");
    a.hear("no chat is open");
    a.quit();
    b.quit();
    std::fs::remove_dir_all(dir).unwrap();
}

/// The languages come over the test network, and letters are translated as they come or one by one.
#[test]
fn letters_in_another_language() {
    let dir = place("languages", false);
    let mut a = Console::start(&dir, &["a.db"]);
    a.say("");
    a.hear("Готово");
    a.hear("на связи");
    let mut b = Console::speak(&dir, &["b.db"], "en_US.UTF-8");
    b.say("");
    b.hear("Done");
    b.hear("online through Tor");
    a.say("/invite Jana");
    let link = a.hear("msgr:2:");
    b.say(&format!("/join {link} Boris"));
    a.hear("знакомы: Jana");
    b.hear("connected: Boris");
    b.say("Ahoj, jak se máš?");
    a.hear("Jana: Ahoj, jak se máš?");
    a.say("/translate 1");
    a.hear("ещё не скачано: общий пакет. Скачать: /language add en");

    b.say("/translate 1");
    b.hear("! Not recognized");
    b.say("/language my en");
    a.say("/languages");
    a.hear("переводятся на язык: Русский");
    assert!(a.hear("языки: ").contains("cs Чешский"));
    for wrong in
        ["/language", "/language my xx", "/language add cs no", "/language eat ru", "/language add"]
    {
        a.say(wrong);
        a.hear("! ");
    }
    a.say("/language drop cs");
    a.hear("! ");
    // The own language is the general package.
    a.say("/language add ru");
    a.hear("общий пакет, 0.6 МБ");
    a.say("/language add cs");
    a.hear("Чешский + общий пакет, 1.2 МБ");
    a.hear("/language add cs tor   через Tor");
    a.hear("/language add cs direct   напрямую");
    a.say("/language add cs direct");
    // Without a word about the way it goes on as it was.
    a.say("/language add cs");
    let ready = Instant::now() + Duration::from_secs(20);
    let both = |a: &mut Console| loop {
        a.say("/languages");
        let (ru, cs) = (a.hear("  en общий пакет (Русский):"), a.hear("  cs Чешский:"));
        if !ru.contains('%') && !cs.contains('%') {
            break;
        }
        assert!(Instant::now() < ready, "{ru} {cs}");
        std::thread::sleep(Duration::from_millis(100));
    };
    both(&mut a);

    a.say("/translate 1");
    assert_eq!(a.hear("⇄"), "  ⇄ Привет, как дела? ← «Ahoj, jak se máš?»");
    a.say("/translate 1");
    a.hear("⇄ Привет, как дела?");
    a.say("/translate");
    a.hear("только вручную");
    a.say("/translate on");
    a.hear("и все новые, с языка: Чешский");
    b.say("Uvidíme se večer");
    a.hear("Jana: Uvidíme se večer");
    a.hear("⇄ Увидимся вечером");
    a.say("/translate off");
    a.hear("только вручную");
    a.say("/language drop cs");
    a.say("/translate on");
    a.hear("ещё не скачано: Чешский. Скачать: /language add cs");

    // Another language to translate into, and the letters come in it once more.
    a.say("/language add cs direct");
    both(&mut a);
    a.say("/language my en");
    a.hear("/language my en tor   через Tor");
    a.say("/language my en direct");
    a.hear("⇄ See you tonight");
    a.say("/language drop en");
    a.say("/languages");
    a.hear("переводятся на язык: Английский");
    a.say("/language my ru");
    a.seen.clear();
    a.say("/translate 1");
    a.hear("ещё не скачано: общий пакет");
    // The former translation is still there, and it is not shown instead.
    a.say("/languages");
    a.hear("переводятся на язык: Русский");
    assert!(!a.seen.iter().any(|line| line.contains("⇄ See")), "{:?}", a.seen);
    a.quit();
    b.quit();
    // Chosen by the person, the language does not change with that of the system.
    let mut b = Console::start(&dir, &["b.db"]);
    b.say("/languages");
    b.hear("переводятся на язык: Английский");
    b.quit();
    // Nobody translates into Kazakh: first of all another language is chosen.
    let mut c = Console::speak(&dir, &["c.db"], "kk_KZ.UTF-8");
    c.say("");
    c.hear("Done");
    for asked in ["/languages", "/language add cs"] {
        c.say(asked);
        c.hear("choose the language to translate into: /language my <code>");
        c.hear("perhaps you understand one of these: ru ");
    }
    c.say("/language my ru");
    c.say("/languages");
    c.hear("messages are translated into: Russian");
    // A language that is still coming when it becomes the own one: the word about the way is meant for it.
    std::fs::write(dir.join("net/walled"), "").unwrap();
    for said in ["/language add cs tor", "/language my cs tor", "/language add cs direct"] {
        c.say(said);
    }
    let ready = Instant::now() + Duration::from_secs(20);
    loop {
        c.say("/languages");
        let (own, cs) = (c.hear("  en general package (Czech):"), c.hear("  cs Czech:"));
        assert!(own.contains('%'), "{own}");
        if !cs.contains('%') {
            break;
        }
        assert!(Instant::now() < ready, "{cs}");
        std::thread::sleep(Duration::from_millis(100));
    }
    c.quit();
    std::fs::remove_dir_all(dir).unwrap();
}

/// Hidden words, lists with ticks, pinned letters and stickers.
#[test]
fn two_processes_share_lists_and_stickers() {
    let dir = place("cards", false);
    let mut a = Console::start(&dir, &["a.db"]);
    a.say("");
    a.hear("Готово");
    let mut b = Console::start(&dir, &["b.db"]);
    b.say("");
    b.hear("Готово");
    a.say("/invite Борис");
    let link = a.hear("msgr:2:");
    b.say(&format!("/join {link} Анна"));
    a.hear("знакомы: Борис");
    b.hear("знакомы: Анна");

    a.say("встреча в **два часа** там");
    b.hear("Анна: встреча в ▒▒▒ ▒▒▒▒ там");
    b.say("/show 1");
    assert_eq!(b.hear("встреча в два часа там"), "  ▒ встреча в два часа там");
    a.say("/pin-message 1");
    b.hear("* Анна: сообщение закреплено: встреча в ▒▒▒ ▒▒▒▒ там");
    // Until the list has been seen, a number says nothing.
    b.say("/unpin-message 1");
    b.hear("! Не найдено");
    b.say("/pinned");
    b.hear("1. встреча в ▒▒▒ ▒▒▒▒ там");
    // The numbers are those that were printed, whatever has been pinned since.
    a.say("потом");
    b.hear("Анна: потом");
    a.say("/pin-message 1");
    b.hear("* Анна: сообщение закреплено: потом");
    b.say("/unpin-message 1");
    a.hear("* Борис: сообщение откреплено: встреча");
    a.say("/todo рис; к ужину: сыр");
    b.hear("Анна: [список]");
    b.hear("    2. [ ] к ужину: сыр");

    a.say("/todo Покупки: молоко; хлеб;");
    b.hear("Анна: [список «Покупки»]");
    b.hear("    1. [ ] молоко");
    b.hear("    2. [ ] хлеб");
    b.say("/tick 2");
    a.hear("☑ 2×1 ← [список «Покупки»]");
    a.say("/tick 2 1");
    b.hear("☑ 2×2 ← [список «Покупки»]");
    a.say("/show 1");
    let who = a.hear("    2. [2] хлеб: ");
    assert!(who.contains("вы") && who.contains("Борис"), "{who}");
    b.say("/untick 2");
    a.say("/untick 2");
    b.hear("☐ ← [список «Покупки»]");
    // Without a number it is the last one that is still there.
    a.say("/todo лишний");
    b.hear("    1. [ ] лишний");
    b.say("/delete 1");
    b.say("/tick 1");
    a.hear("☑ 1×1 ← [список «Покупки»]");
    // And when an older one has been shown again, it is that one.
    b.say("/show 3");
    b.say("/tick 1");
    b.say("/show 3");
    b.hear("    1. [1] рис: вы");
    a.say("/delete 1");
    a.say(&format!("/todo {}", "ж".repeat(101)));
    a.hear("! Слишком большой");
    for wrong in ["/tick 3", "/tick 0", "/todo", "/show", "/unpin-message 3", "/set add нет"] {
        a.say(wrong);
        a.hear("!");
    }

    a.say("/stickers ❤️");
    a.hear("1 Little devil: ");
    a.say("/stickers");
    a.hear("Создать набор в браузере: https://pwnger.github.io/stickers/");
    a.say("/sticker 1 1");
    b.hear("Анна: [стикер 👍]");
    let picture = image::RgbImage::from_fn(120, 90, |x, y| image::Rgb([x as u8, y as u8, 7]));
    picture.save_with_format(dir.join("p"), image::ImageFormat::Png).unwrap();
    a.say("/sticker p");
    b.hear("Анна: [стикер ");
    b.say("/sticker keep 1");
    b.hear("* стикер среди ваших");
    b.say("/stickers");
    let own = b.hear("my ваши: ");
    // Its number is its own and not its place: when one is dropped, the others keep theirs.
    let own = own.trim().rsplit(' ').next().unwrap();
    b.hear("1 Little devil: ");
    b.say(&format!("/sticker my {own}"));
    a.hear("Борис: [стикер ");
    b.say(&format!("/sticker drop {own}"));
    b.say(&format!("/sticker my {own}"));
    b.hear("! Не найдено");
    let (raw, _) = msgr_pack::prepare(&std::fs::read(dir.join("p")).unwrap()).unwrap();
    let one = msgr_pack::Sticker { word: "Shade".into(), emoji: vec!["🌗".into()] };
    let set = msgr_pack::Set::write("Shades", &[(one, raw)]).unwrap();
    std::fs::write(dir.join("s.pwngerStick"), &set).unwrap();
    a.say("/set add s.pwngerStick");
    a.hear("набор добавлен: Shades__");
    // Its number has not been seen yet: another set might stand under it.
    a.say("/set send 7");
    a.hear("! Не найдено");
    a.say("/stickers 🌗");
    a.hear("7 Shades__");
    a.say("/set send 7");
    let line = b.hear("«Shades», стикеров: 1]");
    assert!(line.starts_with("Анна: [набор стикеров "), "{line}");
    b.say("/set add 1");
    b.hear("набор добавлен: Shades__");
    b.say("/stickers 🌗");
    b.hear("7 Shades__");
    b.say("/set save 7 again.pwngerStick");
    b.say("/stickers 🌗");
    b.hear("7 Shades__");
    assert_eq!(std::fs::read(dir.join("again.pwngerStick")).unwrap(), set);
    b.say("/sticker 7 1");
    a.hear("Борис: [стикер ");
    b.say("/set remove 1");
    b.hear("!");
    // A removed set does not leave its number to another one.
    b.say("/set remove 7");
    b.say("/set add again.pwngerStick");
    b.hear("набор добавлен: Shades__");
    b.say("/set remove 7");
    b.hear("! Не найдено");
    b.say("/stickers 🌗");
    b.hear("8 Shades__");
    b.say("/set remove 8");
    b.say("/stickers 🌗");
    b.hear("! Не найдено");
    a.say("/file p");
    b.hear("«p», 0.0 МБ]");
    b.say("/media");
    b.hear("«p», 0.0 МБ]");
    a.quit();
    b.quit();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn three_processes_talk_in_a_group() {
    let dir = place("group", false);
    let mut all: Vec<_> = ["a", "b", "v"]
        .map(|name| {
            let mut c = Console::start(&dir, &[&format!("{name}.db")]);
            c.say("");
            c.hear("Готово");
            c
        })
        .into();
    let (mut v, mut b, mut a) = (all.remove(2), all.remove(1), all.remove(0));
    // The names that the database will take for its keys are not for a copy.
    for name in ["a.db.keys0", "a.db.keys1"] {
        assert!(!dir.join(name).exists());
        a.say(&format!("/backup {name}"));
        a.hear("! Не удалось распознать");
    }
    for (who, name) in [(&mut b, "Борис"), (&mut v, "Вера")] {
        a.say(&format!("/invite {name}"));
        let link = a.hear("msgr:2:");
        who.say(&format!("/join {link} Анна"));
        a.hear(&format!("знакомы: {name}"));
        who.hear("знакомы: Анна");
    }
    a.say("/group Аня Поход в горы");
    a.hear("Поход в горы (3): вы ведёте группу");
    a.say("никого");
    a.hear("пока никого");
    // Anna sees the people she knows under the names she gave them herself.
    for (n, who, name, known) in [(1, &mut b, "Боря", "Борис"), (2, &mut v, "Верочка", "Вера")]
    {
        a.say(&format!("/add {n}"));
        who.hear("Анна зовёт вас в группу: /accept 2");
        a.say("/members");
        a.hear(&format!("{known} — ждём ответа"));
        who.say(&format!("/accept 2 {name}"));
        who.hear("вы в группе");
        a.hear(&format!("теперь в группе: {known}"));
    }
    a.say("всем привет");
    for who in [&mut b, &mut v] {
        who.hear("[Поход в горы] Анна: всем привет");
    }
    a.hear("✓✓ всем привет");
    // Boris and Vera met through Anna and call each other by the names they gave themselves.
    b.say("привет, Вера");
    v.hear("[Поход в горы] Боря: привет, Вера");
    a.hear("[Поход в горы] Борис: привет, Вера");
    b.say("/members");
    b.hear("Анна ведущий");
    b.hear("Боря вы");
    let line = b.hear(". Верочка");
    b.say(&format!("/write {}", line.trim().split('.').next().unwrap()));
    b.say("/list");
    b.hear("(через группу «Поход в горы»)");
    b.say("/verified on");
    b.say("/open 2");
    b.say("/members");
    b.hear("Верочка код сверен");
    a.say("/remove 1");
    a.hear("связь останется, пока вы вместе в группах: Поход в горы");
    a.say("/list");
    a.hear("3: [Поход в горы] — вы ведёте группу");
    // Meant for another one, it must not touch the group that is open.
    b.say("/leave 7");
    b.hear("Не удалось распознать");
    b.say("/leave");
    b.hear("вы больше не в группе");
    v.hear("больше не в группе: Боря");
    a.say("/members");
    let line = a.hear(". Вера");
    let number = line.trim().split('.').next().unwrap().to_owned();
    a.say(&format!("/block {number}"));
    a.hear("* Вы заблокировали этого человека");
    a.say("/members");
    a.hear("Вера Вы заблокировали этого человека");
    a.say(&format!("/write {number}"));
    a.say("ещё одно");
    a.hear("! Вы заблокировали этого человека");
    a.say("/unblock");
    a.hear("* Этот человек больше не заблокирован");
    a.say("/blocked");
    a.hear("Вы никого не заблокировали");
    a.say("/block");
    a.hear("* Вы заблокировали этого человека");
    a.say("/blocked");
    a.hear("1. Вера");
    a.say("/blocked 2");
    a.hear("! Не найдено");
    // By another list than the one that was seen nobody is set free.
    a.say("/conceal");
    a.say("/blocked 1");
    a.hear("! Не найдено");
    a.say("/blocked");
    a.hear("1. Вера");
    a.say("/blocked 1");
    a.hear("* Этот человек больше не заблокирован");
    a.say("/blocked 1");
    a.hear("! Не найдено");
    a.say("/report");
    a.hear("Напишите на abuse-pwnger@pwn-all.com");
    a.say("лично");
    v.hear("Анна: лично");
    a.say("/open 3");
    a.say("/members");
    a.hear("Вера");
    // What was meant for one person does not go to the group when that one cannot be written to.
    a.say("/write 99");
    a.hear("! Не найдено");
    a.say("только Вере");
    a.hear("! чат не открыт: /open <номер>");
    for line in
        [&b"/follow msgrch:\n"[..], b"/open \xff\n", b"/write\t99\n", "/open\u{a0}99\n".as_bytes()]
    {
        a.say("/open 3");
        a.input.write_all(line).unwrap();
        a.hear("! ");
        a.say("только Вере");
        a.hear("! чат не открыт: /open <номер>");
    }
    a.say("/open 3");
    a.say(&format!("/kick {number}"));
    v.hear("вы больше не в группе");
    assert!(!v.seen.iter().any(|line| line.contains("только Вере")), "{:?}", v.seen);
    a.say("/remove 2");
    a.say("/remove 3");
    a.hear("/remove 3 yes");
    a.say("/remove 3 yes");
    a.say("/kick 1");
    a.hear("! чат не открыт: /open <номер>");

    a.say("/channel Вести");
    a.hear("Вести (4): ваш канал");
    a.say("всем читателям");
    a.hear("#Вести: всем читателям");
    a.say("/link");
    let link = a.hear("msgrch:1:");
    b.say(&format!("/follow {link}"));
    b.hear("Вести (4): вы читаете канал");
    b.hear("#Вести: всем читателям");
    b.say("и я");
    b.hear("! Писать сюда может только владелец канала");
    b.say("/list");
    b.hear("4: #Вести — вы читаете канал");
    // The word of a reader takes its time.
    let views = |a: &mut Console, wanted: &str| {
        let all = (0..80).any(|_| {
            a.say("/views");
            std::thread::sleep(Duration::from_millis(200));
            a.hear("\tвсем читателям") == wanted
        });
        assert!(all, "{wanted}");
    };
    views(&mut a, "1\tвсем читателям  ");
    b.say("/react 👍");
    b.hear("! Не найдено");
    a.say("/reactions on");
    a.say("/react 🔥");
    a.hear("🔥 ← всем читателям");
    views(&mut b, "1\tвсем читателям  🔥 1");
    b.say("/react 👍");
    b.hear("👍 ← всем читателям");
    views(&mut a, "1\tвсем читателям  👍 1  🔥 1");
    a.say("/react off");
    a.hear("— ← всем читателям");
    views(&mut a, "1\tвсем читателям  👍 1");
    a.say("/pin-message 1");
    a.hear("вы: сообщение закреплено: всем читателям");
    b.hear("#Вести: сообщение закреплено: всем читателям");
    // Fifty posts and a line about a pin between them: the first post is still one of the fifty.
    for n in 1..50 {
        a.say(&format!("запись {n}"));
        a.hear(&format!("#Вести: запись {n}"));
    }
    views(&mut a, "1\tвсем читателям  👍 1");
    b.say("/remove 4");
    a.say("/remove 4");
    a.hear("/remove 4 yes");
    a.quit();
    b.quit();
    v.quit();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stories_and_what_people_say_about_themselves() {
    let dir = place("stories", false);
    let mut a = Console::speak(&dir, &["a.db"], "en_US.UTF-8");
    a.say("");
    a.hear("online through Tor");
    let mut b = Console::start(&dir, &["b.db"]);
    b.say("");
    b.hear("Готово");
    // Nobody is there to be shown anything.
    let picture = image::RgbImage::from_fn(600, 400, |x, y| image::Rgb([x as u8, y as u8, 90]));
    picture.save(dir.join("p.png")).unwrap();
    a.say("/story p.png");
    a.hear("! Nobody would see it");
    a.say("/stories");
    a.hear("no stories");
    a.say("/invite Boris");
    let link = a.hear("msgr:2:");
    b.say(&format!("/join {link} Анна"));
    a.hear("connected: Boris");
    b.hear("знакомы: Анна");

    // A list keeps the story away from Boris, then nobody is left.
    a.say("/people 1 Work");
    a.hear(": Work — Boris (1)");
    a.say("/people 1 2");
    a.hear("2: Work — Boris (1)");
    // The number of a list that is gone must not become the name of another one.
    a.say("/people 1 9");
    a.hear("! Not found");
    // A group is nobody the stories could be kept away from.
    a.say("/group Ann Trip");
    a.say("/open 1");
    for nobody in ["/people 3 Work", "/people 7 Work", "/audience only 3"] {
        a.say(nobody);
        a.hear("! Not found");
    }
    // A slip must not open the stories to those from whom they are hidden.
    for slip in ["/people 1, 1 Work", "/people , Work"] {
        a.say(slip);
        a.hear("! ");
    }
    a.say("/people");
    a.hear("2: Work — Boris (1)");
    a.say("/audience only 1");
    a.hear("shown to 1, only to: Boris (1)");
    a.say("/audience all 1");
    a.hear("to all contacts, now 0, but not to: Boris (1)");
    a.say("/story p.png");
    a.hear("! Nobody would see it");
    a.say("/audience all");
    a.hear("to all contacts, now 1");
    a.say("/audience some");
    a.hear("! ");

    a.say("/story p.png");
    b.hear("* Анна: новая история");
    b.say("/list");
    b.hear("новая история");
    b.say("/stories");
    b.hear("1. Анна, ");
    for wrong in ["/watch 1", "/watch 2 s.jpg", "/watch 0 s.jpg", "/unstory 1", "/answer 1"] {
        b.say(wrong);
        b.hear("! ");
    }
    b.say("/watch 1 s.jpg\n/watch 1 t.jpg");
    b.hear("история сохранена: s.jpg");
    b.hear("история сохранена: t.jpg");
    let got = image::ImageReader::open(dir.join("s.jpg")).unwrap().decode().unwrap();
    assert_eq!((got.width(), got.height()), (600, 400));
    b.say("/answer 1 🔥");
    a.hear("Boris: (a reaction to the story) 🔥");
    b.say("/answer 1 где это?");
    a.hear("Boris: (about the story) где это?");
    // The word that it was seen goes out after a pause, a short one on a test stand.
    let start = Instant::now();
    while {
        a.say("/stories");
        !a.hear("1. you, ").contains("seen by 1 of 1, Boris")
    } {
        assert!(start.elapsed().as_secs() < 20, "nobody has seen it");
        std::thread::sleep(Duration::from_millis(100));
    }
    a.say("/unstory 1");
    a.say("/stories");
    a.hear("no stories");
    a.say("still here");
    b.hear("Анна: still here");
    b.say("/stories");
    b.hear("историй нет");

    a.say("/about  Up\tand  away ");
    a.hear("you: Up and away");
    b.say("/open 1");
    let until = |b: &mut Console, words: &str| {
        let start = Instant::now();
        loop {
            b.say("/about");
            b.hear("вы: —");
            let line = b.hear("Анна: ");
            if line.contains(words) {
                break line;
            }
            assert!(start.elapsed().as_secs() < 20, "{line}");
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    // The first card says nothing in the chat, so it has to be here before the name.
    until(&mut b, "Up and away");
    // Boris has named her already: a name of her own is only told to him.
    a.say("/name Anna\tK");
    a.hear("you: «Anna K» Up and away");
    b.hear("* Анна теперь называет себя «Anna K»; ");
    a.say("/face p.png");
    a.hear("you: «Anna K» Up and away [photo ");
    // Somebody nobody has named yet.
    a.say("/invite");
    a.hear("msgr:");
    a.say("/list");
    a.hear("4: New contact 4 ");
    let line = until(&mut b, "«Anna K» Up and away [фото ");
    let number = line.split("[фото ").nth(1).unwrap().split(',').next().unwrap();
    b.say(&format!("/save {number} face.jpg"));
    b.say("/about");
    b.hear("вы: —");
    let face = image::ImageReader::open(dir.join("face.jpg")).unwrap().decode().unwrap();
    assert_eq!((face.width(), face.height()), (512, 512));
    b.say("/hide тихий омут");
    b.say(&format!("/save {number} again.jpg"));
    b.hear("! Не найдено");
    a.quit();
    b.quit();
    std::fs::remove_dir_all(&dir).unwrap();
}
