# The console

**English** | [Русский](console.ru.md)

```sh
pwnger-cli a.db
```

`a.db` is the encrypted database: it appears at the first start. In a terminal the program then goes through five steps: what it is, what to expect from it with the terms to accept, a name and a line about yourself, a password, the 24 words. A script sets `MSGR_PASSWORD` and answers with lines instead: an empty one, or the 24 words and the backup file. Later the program asks for the password too, unless it is in `MSGR_PASSWORD`. The language is taken from `LC_ALL`, `LC_MESSAGES` or `LANG`.

| What | Commands |
|---|---|
| Getting connected | `/invite [name]` prints a link, `/join <link> [name]` accepts it (without a name the contact is called what they call themselves), `/code` shows the security code: compare it with the one the other person sees, and if they match, `/verified on` |
| Writing | `/open <number>` and just text, `/photo <file>`, `/file <file>` sends a file as it is, up to 256 MiB (above 2 MiB with `/direct on`, except in a channel), `/photo-once <file>` a photo to be viewed once, `/save <number> <file>`, `/get` receives a big file, `/delete <N>` deletes on your side and takes it out of the queue (a delivery already under way may succeed, a channel post stays in the channel), `/reply 1 <text>`, `/react 👍`, `/timer 1d` makes new messages disappear a day after they have been sent or shown (an undelivered one waits longer); what the terminal has printed stays |
| Together | `**words**` are hidden until `/show <N>`; `/todo Shopping: milk; bread` makes a list, `/tick <point>` ticks a point of the last one, `/show <N>` tells who has ticked what; `/pin-message <N>` pins for everybody, `/pinned`, `/unpin-message <number>`; `/media` lists the attachments of the chat |
| Stickers | `/stickers [emoji]`, `/sticker <set> <number>` or `/sticker <picture file>`; `/sticker keep <N>` keeps the one from message N, `/sticker my <number>` sends it, `/sticker drop <number>` removes it; `/set add <file>` or `/set add <N>` adds a set `.pwngerStick`, `/set send`, `/set save`, `/set remove` |
| Stories | `/stories` lists them, `/watch <N> <file>` saves one and so watches it, `/answer <N> <text or a smile>`, `/story <photo>` shows yours for 24 hours, `/unstory <N>` takes it back, `/audience all` or `only` and numbers, `/people <numbers,with,commas> <title or number>` is a list of contacts of your own |
| About you | `/name <name>` of up to 16 characters, `/about <text>` of up to 64 characters, `/face <photo>`, `off` removes it |
| Order | `/find <words>`, `/pin on`, `/hide`: asks for a password, and the chat appears when you type it into `/find` |
| Keep everything | `/backup <file>`; a new database asks for the 24 words and this file. Disappearing messages, attachments to be seen once and unsent recordings are not in it. After restoring erase the database on the old device. If you lead a channel, make the backup after your last post |
| Group | `/group <your name> <title>` (the name is one word here), `/add <contact number>`, `/members` numbers them, `/kick <number in the list>`, `/confirm`, `/accept <group number> <your name>`, `/leave` |
| Channel | `/channel <title>`, `/link`, `/follow <link>` |
| Translation, on this computer only | `/languages`, `/language add <code>`, `/language drop <code>`, `/language my <code>`; `/translate on` or `/translate off` for the open chat, `/translate <N>` for one message |
| Network | `/status`, `/log`, `/reconnect`, `/bridges <file>`, `/only-bridges on`, `/avoid RU BY`, `/mailbox <link>` |
| Without internet | `/near on`, `/share on`, `/export <file>`, `/import <file>` |

`/help` shows all the commands, `/terms` and `/privacy` the terms of use and the privacy policy. Words that somebody made bold, italic, underlined or struck through look so in a terminal that can show it; the console itself sends plain text.
