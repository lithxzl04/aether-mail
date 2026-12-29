//! Questions about mail, on mail.sock. Both directions carry JSON with its length in front, as
//! four big-endian bytes. Only the content of a file is not JSON. It follows its answer in the same
//! way, or its question if it is for a draft.
use crate::{check_peer, invalid, read_until};
use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::Path,
    time::{Duration, Instant},
};

/// The flags that a program may change.
pub const SEEN: &str = "$seen";
pub const STARRED: &str = "$flagged";
/// Where a program may move a message. To the inbox only from the trash.
pub const ARCHIVE: &str = "archive";
pub const TRASH: &str = "trash";
pub const INBOX: &str = "inbox";

/// In the HTML of a message, this, a colon and a number stand in the place of the address of a
/// picture, see [`Mail::picture`]. For an attached one it is its `cid:` address and no number.
pub const PICTURE: &str = "aether-picture";

/// A text of 1 MiB can grow sixfold, because JSON writes control characters as `\u0001`.
const ANSWER: usize = 8 * 1024 * 1024;

/// Errors in an answer about a file: the connection to the server broke, so asking again can help,
/// nobody could ask the server in time, the message or the file is gone, or the server's answer
/// makes no sense.
pub const INTERRUPTED: &str = "interrupted";
pub const UNREACHABLE: &str = "unreachable";
pub const GONE: &str = "gone";
pub const PROTOCOL: &str = "protocol";
/// Error in an answer about a draft: more than a message can hold.
pub const TOO_LARGE: &str = "too-large";

/// The kind of a picture by its first bytes, or `None` if it is none that Aether shows.
pub fn picture_kind(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

pub fn send(socket: &UnixStream, message: &Value) -> io::Result<()> {
    send_bytes(socket, message.to_string().as_bytes())
}

pub fn send_bytes(mut socket: &UnixStream, body: &[u8]) -> io::Result<()> {
    let length = u32::try_from(body.len()).map_err(|_| invalid())?;
    let mut frame = length.to_be_bytes().to_vec();
    frame.extend_from_slice(body);
    socket.write_all(&frame)
}

/// Waits for a message of at most `most` bytes to begin, forever without `patience`, and then 2
/// seconds for the rest of it.
pub fn receive(
    socket: &mut UnixStream,
    most: usize,
    patience: Option<Duration>,
) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    socket.set_read_timeout(patience)?;
    socket.read_exact(&mut length[..1])?;
    let deadline = Instant::now() + Duration::from_secs(2);
    read_until(socket, &mut length[1..], deadline)?;
    let length = u32::from_be_bytes(length) as usize;
    if length > most {
        return Err(invalid());
    }
    let mut message = vec![0; length];
    read_until(socket, &mut message, deadline)?;
    Ok(message)
}

/// A connection to mail.sock. It ends when Aether is locked.
pub struct Mail(UnixStream);

#[derive(Debug, PartialEq)]
pub struct Mailbox {
    pub id: i64,
    pub account: u64,
    pub name: String,
    /// Such as `inbox` or `trash`.
    pub role: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub id: u64,
    pub address: String,
    /// The name that recipients see, or empty.
    pub name: String,
    /// Whether Aether files the copies of sent mail. `None` if the server does it in any case.
    pub copies: Option<bool>,
}

pub struct Mailboxes {
    pub revision: u64,
    pub accounts: Vec<Account>,
    pub mailboxes: Vec<Mailbox>,
    pub refused: Refused,
}

/// Changes that Aether gave up, because the server refused them or did not confirm them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Refused {
    pub count: u64,
    last: i64,
}

pub struct Order {
    pub revision: u64,
    pub messages: Vec<i64>,
    /// Absent when a daemon predates counts.
    pub unread: Option<usize>,
}

/// How a list is sorted. Where that is the same for two messages, the newer one comes first.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sort {
    #[default]
    Newest,
    /// Unread ones first.
    Unread,
    /// By the name that the list shows.
    Sender,
    /// Without `Re:` and the like, so that a conversation stands together.
    Subject,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Only for showing. After the message is gone, another one can get the same number.
    pub id: i64,
    pub account: u64,
    folder: u64,
    /// The server's name for it.
    remote: String,
    pub sender: String,
    pub subject: String,
    /// Seconds since 1970 by the server's clock, or 0.
    pub received: i64,
    pub flags: Vec<String>,
    /// False also when attachments have not yet been indexed.
    pub attached: bool,
}

/// The name in `Name <address>`, or the address if there is none. A sender can choose any name,
/// so the open message shows both.
pub fn name(sender: &str) -> &str {
    let Some((name, address)) = sender.split_once('<') else {
        return sender.trim();
    };
    match name.trim().trim_matches('"').trim() {
        "" => address.split('>').next().unwrap_or(address),
        name => name,
    }
}

/// How much of a message's text is there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// It was not fetched yet.
    Waiting,
    Whole,
    /// Only its beginning.
    Cut,
    /// The server has no text of it, or not one that Aether can read.
    Unreadable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub name: String,
    /// Its media type, such as `image/png`.
    pub kind: String,
    /// `None` if only its beginning was fetched. Then more of them may follow.
    pub size: Option<u64>,
}

#[derive(Debug, PartialEq)]
pub struct Text {
    /// If it is `Waiting` or `Unreadable`, what came with the list: the subject or a preview.
    pub text: String,
    pub state: State,
    /// Whether [`Mail::html`] has it as HTML too, perhaps only after [`Mail::fetch`].
    pub html: bool,
    pub attachments: Vec<Attachment>,
}

/// What became of a request to move a message.
#[derive(Debug, PartialEq)]
pub enum Moved {
    /// It is sent soon, and can be taken back until then.
    Stored,
    /// The message is not there any more, or cannot go there from where it is.
    Gone,
    /// The account has this many folders for it, and not one.
    NoFolder(u64),
}

/// What was typed. Nothing in it has to be valid before it is sent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Typed {
    pub account: u64,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    /// The message that it answers, and its conversation, as [`Mail::reply`] gave them.
    pub answers: String,
    pub references: String,
}

/// Who gets the answer to a message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reply {
    Sender,
    All,
    Forward,
}

/// A stored draft, and how often it was saved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kept {
    pub draft: i64,
    revision: i64,
}

/// A file of a draft.
#[derive(Clone, Debug, PartialEq)]
pub struct Attached {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub size: u64,
    /// All of its content is there.
    pub whole: bool,
}

#[derive(Debug, PartialEq)]
pub struct Saved {
    pub kept: Kept,
    pub typed: Typed,
    pub files: Vec<Attached>,
}

/// A draft in a list.
#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub draft: i64,
    pub account: u64,
    pub to: String,
    pub subject: String,
    /// Seconds since 1970.
    pub edited: i64,
}

/// What became of a request to send a draft.
#[derive(Debug, PartialEq)]
pub enum Sent {
    /// It leaves soon, and can be taken back until then.
    Queued,
    /// The draft was changed meanwhile, for example in another window.
    Changed,
    /// This is no address.
    Address(String),
    Nobody,
    /// A file is not completely there.
    File,
    TooLarge,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recipient {
    pub address: String,
    /// `queued`, `accepted`, `refused`, `deferred`, `unknown` or `canceled`.
    pub state: String,
    /// It is being sent right now.
    pub sending: bool,
    /// When it is sent, or tried again, in seconds since 1970.
    pub due: u64,
    /// The last answer of the server.
    pub code: Option<u16>,
    /// It was refused so often that Aether does not try again by itself.
    pub stopped: bool,
}

/// A sent message that did not reach everybody yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Departing {
    pub heading: Heading,
    pub recipients: Vec<Recipient>,
    /// There is no copy in the folder for sent mail.
    pub uncopied: bool,
    /// Nothing of it was sent yet.
    pub untouched: bool,
}

/// What the user knows or wants about a message that did not reach everybody.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decision {
    /// It did arrive.
    Arrived,
    GiveUp,
    /// It may arrive twice.
    Again,
}

/// A calendar, and how its last download went.
#[derive(Clone, Debug, PartialEq)]
pub struct Calendar {
    pub id: u64,
    pub name: String,
    /// Such as `current` or `refused`. More can follow after a comma. Empty if the daemon downloads
    /// nothing.
    pub state: String,
    /// When all of it was last here, in seconds since 1970.
    pub checked: Option<i64>,
}

/// One date of an event.
#[derive(Clone, Debug, PartialEq)]
pub struct Date {
    /// Only for showing, like the number of a message.
    pub event: i64,
    pub calendar: u64,
    /// In seconds since 1970. The end does not belong to it.
    pub start: i64,
    pub end: i64,
    /// It has whole days and no times.
    pub whole: bool,
    pub title: String,
    pub place: String,
    /// Aether cannot read all of the event, so its time may be wrong, or dates may be missing.
    pub unsure: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Days {
    pub calendars: Vec<Calendar>,
    /// By their start.
    pub dates: Vec<Date>,
    /// There are more than one answer holds.
    pub more: bool,
    /// How many events have no date that Aether can read.
    pub lost: u64,
}

impl Row {
    pub fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|other| other == flag)
    }

    /// Whether both are the same message, which equal numbers do not tell.
    pub fn is(&self, other: &Self) -> bool {
        let name = |row: &Self| (row.account, row.folder, row.remote.clone());
        name(self) == name(other)
    }
}

/// A file inside a message, as the server names it now.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub attachment: Attachment,
    /// Content-ID, returned only for an inline preview request.
    pub cid: Option<String>,
    /// How the daemon finds it.
    part: String,
    /// More bytes than this it cannot have.
    pub most: u64,
}

pub struct Piece {
    pub bytes: Vec<u8>,
    /// Where to go on, or `None` after the last one. It is not a length.
    pub next: Option<u64>,
    /// Some of it could not be read.
    pub damaged: bool,
}

/// Ends a connection when it is dropped, also while another thread waits for an answer on it.
pub struct Stopper(UnixStream);

impl Drop for Stopper {
    fn drop(&mut self) {
        // It fails if the connection has ended already.
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

fn attachment(value: &Value) -> io::Result<Attachment> {
    Ok(Attachment {
        name: text(&value["name"])?,
        kind: text(&value["kind"])?,
        size: value["size"].as_u64(),
    })
}

/// No text contains a NUL, which C libraries take for its end.
fn text(value: &Value) -> io::Result<String> {
    let text = value.as_str().ok_or_else(invalid)?;
    Ok(text.replace('\0', "\u{fffd}"))
}

fn number<T>(value: Option<T>) -> io::Result<T> {
    value.ok_or_else(invalid)
}

fn list<T>(value: &Value, each: impl Fn(&Value) -> io::Result<T>) -> io::Result<Vec<T>> {
    let list = value.as_array().ok_or_else(invalid)?;
    list.iter().map(each).collect()
}

fn heading(value: &Value) -> io::Result<Heading> {
    Ok(Heading {
        draft: number(value["id"].as_i64())?,
        account: number(value["account"].as_u64())?,
        to: text(&value["to"])?,
        subject: text(&value["subject"])?,
        edited: number(value["edited"].as_i64())?,
    })
}

fn typed(value: &Value) -> io::Result<Typed> {
    Ok(Typed {
        account: number(value["account"].as_u64())?,
        to: text(&value["to"])?,
        cc: text(&value["cc"])?,
        bcc: text(&value["bcc"])?,
        subject: text(&value["subject"])?,
        body: text(&value["body"])?,
        answers: text(&value["answers"])?,
        references: text(&value["references"])?,
    })
}

fn date(value: &Value) -> io::Result<Date> {
    Ok(Date {
        event: number(value["event"].as_i64())?,
        calendar: number(value["calendar"].as_u64())?,
        start: number(value["start"].as_i64())?,
        end: number(value["end"].as_i64())?,
        whole: number(value["whole"].as_bool())?,
        title: text(&value["title"])?,
        place: text(&value["place"])?,
        unsure: number(value["unsure"].as_bool())?,
    })
}

impl Mail {
    pub fn open(path: &Path) -> io::Result<Self> {
        let socket = UnixStream::connect(path)?;
        check_peer(&socket)?;
        Ok(Self(socket))
    }

    fn ask(&mut self, question: &Value, patience: Option<Duration>) -> io::Result<Value> {
        let sent = send(&self.0, question);
        self.hear(sent, patience)
    }

    /// An answer that comes too late would be taken for the one to the next question, so that one
    /// gets a new connection. Not after the daemon has ended this one, as a lock does. A
    /// [`stopper`](Self::stopper) from before does not end the new one.
    fn receive(&mut self, patience: Option<Duration>) -> io::Result<Vec<u8>> {
        use io::ErrorKind::{BrokenPipe, ConnectionReset, UnexpectedEof};
        let answer = receive(&mut self.0, ANSWER, patience);
        if let Err(error) = &answer
            && ![BrokenPipe, ConnectionReset, UnexpectedEof].contains(&error.kind())
        {
            let daemon = self.0.peer_addr();
            let _ = self.0.shutdown(Shutdown::Both);
            if let Some(path) = daemon.ok().as_ref().and_then(|at| at.as_pathname())
                && let Ok(new) = Self::open(path)
            {
                *self = new;
            }
        }
        answer
    }

    /// A daemon that is locked answers at once and closes, so the question may not get out. Its
    /// answer still counts.
    fn hear(&mut self, sent: io::Result<()>, patience: Option<Duration>) -> io::Result<Value> {
        let answer = self.receive(patience);
        let answer = answer.map_err(|error| sent.err().unwrap_or(error))?;
        let answer: Value = serde_json::from_slice(&answer)?;
        match answer["error"].as_str() {
            Some(error) => Err(io::Error::other(error.to_owned())),
            None => Ok(answer),
        }
    }

    fn get(&mut self, question: &Value) -> io::Result<Value> {
        self.ask(question, Some(Duration::from_secs(15)))
    }

    pub fn mailboxes(&mut self) -> io::Result<Mailboxes> {
        let answer = self.get(&json!({"ask":"mailboxes"}))?;
        Ok(Mailboxes {
            revision: number(answer["revision"].as_u64())?,
            accounts: list(&answer["accounts"], |account| {
                Ok(Account {
                    id: number(account["id"].as_u64())?,
                    address: text(&account["address"])?,
                    name: text(&account["name"])?,
                    copies: account["copies"].as_bool(),
                })
            })?,
            mailboxes: list(&answer["mailboxes"], |mailbox| {
                let role = &mailbox["role"];
                Ok(Mailbox {
                    id: number(mailbox["id"].as_i64())?,
                    account: number(mailbox["account"].as_u64())?,
                    name: text(&mailbox["name"])?,
                    role: (!role.is_null()).then(|| text(role)).transpose()?,
                })
            })?,
            refused: Refused {
                count: number(answer["refused"]["count"].as_u64())?,
                last: number(answer["refused"]["last"].as_i64())?,
            },
        })
    }

    /// Every message in any of at most 100 mailboxes.
    pub fn order(&mut self, mailboxes: &[i64], sort: Sort) -> io::Result<Order> {
        let by = match sort {
            Sort::Newest => Value::Null,
            Sort::Unread => "unread".into(),
            Sort::Sender => "sender".into(),
            Sort::Subject => "subject".into(),
        };
        let mut order: Option<Order> = None;
        let mut after = Value::Null;
        loop {
            let question =
                json!({"ask":"order","mailboxes":mailboxes,"by":by,"after":after,"count":true});
            let answer = self.get(&question)?;
            let messages = list(&answer["messages"], |id| number(id.as_i64()))?;
            let next = answer["next"].clone();
            let unread = match answer.get("unread") {
                None | Some(Value::Null) => None,
                Some(n) => {
                    Some(number(n.as_u64().filter(|n| *n <= messages.len() as u64))? as usize)
                }
            };
            match &mut order {
                // The first revision counts, so a change in between is not missed.
                Some(order) => {
                    order.unread = order.unread.zip(unread).map(|(a, b)| a + b);
                    order.messages.extend(messages);
                }
                None => {
                    let revision = number(answer["revision"].as_u64())?;
                    order = Some(Order {
                        revision,
                        messages,
                        unread,
                    });
                }
            }
            if let Some(order) = order.take_if(|_| next.is_null()) {
                return Ok(order);
            }
            if after == next {
                return Err(invalid());
            }
            after = next;
        }
    }

    /// Up to 200 messages, without those that are gone.
    pub fn rows(&mut self, messages: &[i64]) -> io::Result<Vec<Row>> {
        let answer = self.get(&json!({"ask":"rows","messages":messages,"attachments":true}))?;
        list(&answer["rows"], |row| {
            Ok(Row {
                id: number(row["id"].as_i64())?,
                account: number(row["account"].as_u64())?,
                folder: number(row["folder"].as_u64())?,
                remote: row["remote"].as_str().ok_or_else(invalid)?.to_owned(),
                sender: text(&row["sender"])?,
                subject: text(&row["subject"])?,
                received: number(row["received"].as_i64())?,
                flags: list(&row["flags"], text)?,
                attached: match row.get("attached") {
                    None => false,
                    Some(v) => v.as_bool().ok_or_else(invalid)?,
                },
            })
        })
    }

    /// The calendars and all dates that overlap this time, in seconds since 1970, which can be a
    /// year at most. Without any time only the calendars.
    pub fn days(&mut self, from: i64, until: i64) -> io::Result<Days> {
        let answer = self.get(&json!({"ask":"days","from":from,"until":until}))?;
        Ok(Days {
            calendars: list(&answer["calendars"], |one| {
                Ok(Calendar {
                    id: number(one["id"].as_u64())?,
                    name: text(&one["name"])?,
                    state: text(&one["state"])?,
                    checked: one["checked"].as_i64(),
                })
            })?,
            dates: list(&answer["dates"], date)?,
            more: number(answer["more"].as_bool())?,
            lost: number(answer["lost"].as_u64())?,
        })
    }

    /// A date as [`Mail::days`] gave it, with its whole title and place, and what else is written
    /// there. `None` if it is gone.
    pub fn event(&mut self, one: &Date) -> io::Result<Option<(Date, String)>> {
        let question = json!({"ask":"event","event":one.event,"start":one.start});
        let answer = self.get(&question)?;
        if answer["date"].is_null() {
            return Ok(None);
        }
        Ok(Some((date(&answer["date"])?, text(&answer["text"])?)))
    }

    /// `None` if the message is gone.
    pub fn text(&mut self, message: i64) -> io::Result<Option<Text>> {
        let answer = self.get(&json!({"ask":"text","message":message}))?;
        if answer["text"].is_null() {
            return Ok(None);
        }
        Ok(Some(Text {
            text: text(&answer["text"])?,
            state: match answer["state"].as_str() {
                Some("waiting") => State::Waiting,
                Some("whole") => State::Whole,
                Some("cut") => State::Cut,
                Some("unreadable") => State::Unreadable,
                _ => return Err(invalid()),
            },
            html: number(answer["html"].as_bool())?,
            attachments: list(&answer["attachments"], attachment)?,
        }))
    }

    /// The HTML of a message as its sender wrote it, so nothing in it can be trusted. Only the
    /// addresses of pictures that may be loaded became numbers, see [`PICTURE`]. `None` if it has
    /// to be [fetched](Self::fetch) first.
    pub fn html(&mut self, message: i64) -> io::Result<Option<String>> {
        let answer = self.get(&json!({"ask":"html","message":message,"pictures":true}))?;
        match &answer["html"] {
            Value::Null if answer.get("html").is_some() => Ok(None),
            html => text(html).map(Some),
        }
    }

    /// The picture with this number in the [HTML](Self::html) of a message. The daemon loads it
    /// from the internet, so its sender learns that somebody reads the message.
    pub fn picture(&mut self, message: i64, number: usize) -> io::Result<Vec<u8>> {
        self.get(&json!({"ask":"picture","message":message,"number":number}))?;
        self.receive(Some(Duration::from_secs(15)))
    }

    /// Asks for more of a message that the user opened while its text is [`State::Waiting`] or
    /// [`State::Cut`], or while its HTML is not there. [`change`](Self::change) returns once more is there.
    pub fn fetch(&mut self, row: &Row) -> io::Result<()> {
        let question = json!({"ask":"fetch","account":row.account,"folder":row.folder,
            "remote":row.remote});
        self.get(&question).map(drop)
    }

    /// All files in a message. The daemon asks the server, so this can take minutes.
    pub fn files(&mut self, row: &Row) -> io::Result<Vec<File>> {
        Ok(self.list_files(row, false)?.unwrap_or_default())
    }

    /// `None` means that the daemon does not supply Content-IDs.
    pub fn inline_files(&mut self, row: &Row) -> io::Result<Option<Vec<File>>> {
        self.list_files(row, true)
    }

    fn list_files(&mut self, row: &Row, inline: bool) -> io::Result<Option<Vec<File>>> {
        let mut question = json!({"ask":"files","account":row.account,"folder":row.folder,
            "remote":row.remote});
        if inline {
            question["inline"] = json!(true);
        }
        let answer = self.ask(&question, None)?;
        if inline && answer["inline"] != true {
            return Ok(None);
        }
        list(&answer["files"], |file| {
            Ok(File {
                attachment: attachment(file)?,
                cid: file["cid"].as_str().map(str::to_owned),
                part: file["part"].as_str().ok_or_else(invalid)?.to_owned(),
                most: number(file["most"].as_u64())?,
            })
        })
        .map(Some)
    }

    /// A piece of a file, from the beginning with 0. It can take minutes too. After an
    /// [`INTERRUPTED`] the same one can be asked for again.
    pub fn piece(&mut self, row: &Row, file: &File, from: u64) -> io::Result<Piece> {
        let question = json!({"ask":"piece","account":row.account,"folder":row.folder,
            "remote":row.remote,"part":file.part,"from":from});
        let answer = self.ask(&question, None)?;
        let next = &answer["next"];
        Ok(Piece {
            next: (!next.is_null())
                .then(|| number(next.as_u64()))
                .transpose()?,
            damaged: number(answer["damaged"].as_bool())?,
            bytes: self.receive(Some(Duration::from_secs(15)))?,
        })
    }

    pub fn stopper(&self) -> io::Result<Stopper> {
        self.0.try_clone().map(Stopper)
    }

    /// Sets or clears [`SEEN`] or [`STARRED`]. The daemon keeps the change until the server has
    /// it. False if the message is gone.
    pub fn flag(&mut self, row: &Row, flag: &str, on: bool) -> io::Result<bool> {
        let answer = self.get(
            &json!({"ask":"flag","account":row.account,"folder":row.folder,
            "remote":row.remote,"flag":flag,"on":on}),
        )?;
        number(answer["stored"].as_bool())
    }

    /// Moves a message to [`ARCHIVE`], [`TRASH`] or [`INBOX`].
    pub fn relocate(&mut self, row: &Row, to: &str) -> io::Result<Moved> {
        let answer = self.get(
            &json!({"ask":"move","account":row.account,"folder":row.folder,
            "remote":row.remote,"to":to}),
        )?;
        Ok(match number(answer["stored"].as_bool())? {
            true => Moved::Stored,
            false => answer["folders"]
                .as_u64()
                .map_or(Moved::Gone, Moved::NoFolder),
        })
    }

    /// Deletes a message for good. It has to be in the trash and in no other mailbox.
    pub fn destroy(&mut self, row: &Row) -> io::Result<Moved> {
        let answer = self.get(
            &json!({"ask":"destroy","account":row.account,"folder":row.folder,
            "remote":row.remote}),
        )?;
        Ok(match number(answer["stored"].as_bool())? {
            true => Moved::Stored,
            false => Moved::Gone,
        })
    }

    /// Takes back a move or a deletion. False if it was sent already.
    pub fn take_back(&mut self, row: &Row) -> io::Result<bool> {
        let answer = self.get(
            &json!({"ask":"undo","account":row.account,"folder":row.folder,
            "remote":row.remote}),
        )?;
        number(answer["undone"].as_bool())
    }

    /// Forgets the refused changes, once the user knows about them.
    pub fn dismiss(&mut self, refused: Refused) -> io::Result<()> {
        self.get(&json!({"ask":"dismiss","last":refused.last}))?;
        Ok(())
    }

    /// The beginning of an answer to a message, which is stored nowhere yet. False if Aether does
    /// not know enough about the message: until more of it was [fetched](Self::fetch), a reply goes
    /// to whom the list names and stands outside the conversation. `None` if the message is gone.
    pub fn reply(&mut self, message: i64, to: Reply) -> io::Result<Option<(Typed, bool)>> {
        let to = match to {
            Reply::Sender => "sender",
            Reply::All => "all",
            Reply::Forward => "forward",
        };
        let answer = self.get(&json!({"ask":"reply","message":message,"to":to}))?;
        match &answer["typed"] {
            Value::Null if answer.get("typed").is_some() => Ok(None),
            value => Ok(Some((typed(value)?, number(answer["known"].as_bool())?))),
        }
    }

    /// Stores what was typed. If `over` was changed, sent or thrown away meanwhile, this becomes a
    /// draft of its own.
    pub fn save(&mut self, over: Option<Kept>, typed: &Typed) -> io::Result<Kept> {
        let Typed {
            account,
            to,
            cc,
            bcc,
            subject,
            body,
            answers,
            references,
        } = typed;
        let (draft, revision) = (over.map(|o| o.draft), over.map(|o| o.revision));
        let answer = self.get(
            &json!({"ask":"save","draft":draft,"revision":revision,"typed":{
            "account":account,"to":to,"cc":cc,"bcc":bcc,"subject":subject,"body":body,
            "answers":answers,"references":references}}),
        )?;
        Ok(Kept {
            draft: number(answer["draft"].as_i64())?,
            revision: number(answer["revision"].as_i64())?,
        })
    }

    /// Announces a file for a draft, whose content has to follow. `None` if the draft was sent or
    /// thrown away.
    pub fn attach(
        &mut self,
        draft: i64,
        name: &str,
        kind: &str,
        size: u64,
    ) -> io::Result<Option<i64>> {
        let question = json!({"ask":"attach","draft":draft,"name":name,"kind":kind,"size":size});
        Ok(self.get(&question)?["file"].as_i64())
    }

    /// Adds at most 1 MiB to a file, which has to begin where the last piece ended. Returns where
    /// the next one begins, or `None` if the file was removed.
    pub fn fill(&mut self, file: i64, from: u64, content: &[u8]) -> io::Result<Option<u64>> {
        let sent = send(&self.0, &json!({"ask":"fill","file":file,"from":from}));
        let sent = sent.and_then(|()| send_bytes(&self.0, content));
        Ok(self.hear(sent, Some(Duration::from_secs(15)))?["next"].as_u64())
    }

    /// Removes a file from a draft.
    pub fn detach(&mut self, file: i64) -> io::Result<bool> {
        let answer = self.get(&json!({"ask":"detach","file":file}))?;
        number(answer["done"].as_bool())
    }

    /// Throws a draft away, or brings it back shortly after. False if it was too late.
    pub fn discard(&mut self, draft: i64, on: bool) -> io::Result<bool> {
        let answer = self.get(&json!({"ask":"discard","draft":draft,"on":on}))?;
        number(answer["done"].as_bool())
    }

    /// The drafts that were not sent, last edited first.
    pub fn drafts(&mut self) -> io::Result<Vec<Heading>> {
        list(&self.get(&json!({"ask":"drafts"}))?["drafts"], heading)
    }

    /// `None` if it is gone. A draft that was sent is still there.
    pub fn draft(&mut self, draft: i64) -> io::Result<Option<Saved>> {
        let answer = self.get(&json!({"ask":"draft","draft":draft}))?;
        if answer.get("draft").is_some_and(Value::is_null) {
            return Ok(None);
        }
        let file = |file: &Value| {
            Ok(Attached {
                id: number(file["id"].as_i64())?,
                name: text(&file["name"])?,
                kind: text(&file["kind"])?,
                size: number(file["size"].as_u64())?,
                whole: number(file["whole"].as_bool())?,
            })
        };
        Ok(Some(Saved {
            kept: Kept {
                draft,
                revision: number(answer["revision"].as_i64())?,
            },
            typed: typed(&answer["draft"])?,
            files: list(&answer["files"], file)?,
        }))
    }

    /// Sends a draft as it was saved. It leaves after ten seconds, or after the next unlock.
    pub fn send(&mut self, kept: Kept) -> io::Result<Sent> {
        // A large message takes a while to build and to store.
        let question = json!({"ask":"send","draft":kept.draft,"revision":kept.revision});
        let answer = self.ask(&question, Some(Duration::from_secs(120)))?;
        if number(answer["sent"].as_bool())? {
            return Ok(Sent::Queued);
        }
        Ok(match answer["why"].as_str() {
            None => Sent::Changed,
            Some("address") => Sent::Address(text(&answer["address"])?),
            Some("nobody") => Sent::Nobody,
            Some("file") => Sent::File,
            Some(TOO_LARGE) => Sent::TooLarge,
            Some(_) => Sent::Other,
        })
    }

    /// The sent messages that need time or the user, oldest first.
    pub fn outbox(&mut self) -> io::Result<Vec<Departing>> {
        let recipient = |one: &Value| {
            Ok(Recipient {
                address: text(&one["address"])?,
                state: text(&one["state"])?,
                sending: number(one["sending"].as_bool())?,
                due: number(one["due"].as_u64())?,
                code: one["code"].as_u64().and_then(|code| code.try_into().ok()),
                stopped: number(one["stopped"].as_bool())?,
            })
        };
        let answer = self.get(&json!({"ask":"outbox"}))?;
        list(&answer["outbox"], |one| {
            Ok(Departing {
                heading: heading(one)?,
                recipients: list(&one["recipients"], recipient)?,
                uncopied: number(one["uncopied"].as_bool())?,
                untouched: number(one["untouched"].as_bool())?,
            })
        })
    }

    /// Makes a sent message a draft again. Whoever has it already is no recipient any more. False
    /// while it is being sent, or while nobody knows whether it arrived.
    pub fn recall(&mut self, draft: i64) -> io::Result<bool> {
        let answer = self.get(&json!({"ask":"recall","draft":draft}))?;
        number(answer["undone"].as_bool())
    }

    /// False if there was nothing to decide.
    pub fn decide(&mut self, draft: i64, decision: Decision) -> io::Result<bool> {
        let how = match decision {
            Decision::Arrived => "sent",
            Decision::GiveUp => "cancel",
            Decision::Again => "again",
        };
        let answer = self.get(&json!({"ask":"decide","draft":draft,"how":how}))?;
        number(answer["done"].as_bool())
    }

    /// Changes how an account sends. `None` leaves it as it is. False if the account is gone.
    pub fn sender(
        &mut self,
        account: u64,
        name: Option<&str>,
        copies: Option<bool>,
    ) -> io::Result<bool> {
        let question = json!({"ask":"sender","account":account,"name":name,"copies":copies});
        number(self.get(&question)?["stored"].as_bool())
    }

    /// Waits until the mail is not as it was at `revision`, however long that takes. Needs a
    /// connection of its own.
    pub fn change(&mut self, revision: u64) -> io::Result<u64> {
        let answer = self.ask(&json!({"ask":"change","since":revision}), None)?;
        number(answer["revision"].as_u64())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::net::UnixListener, sync::mpsc, thread};

    /// Answers each question with the next of `answers`, and returns the questions.
    fn scripted(answers: Vec<Value>) -> (Mail, thread::JoinHandle<Vec<Value>>) {
        let (client, mut server) = UnixStream::pair().unwrap();
        let talk = move || {
            let answer = |answer| {
                let question = receive(&mut server, 1024, None).unwrap();
                send(&server, answer).unwrap();
                serde_json::from_slice(&question).unwrap()
            };
            answers.iter().map(answer).collect()
        };
        (Mail(client), thread::spawn(talk))
    }

    #[test]
    fn a_refusal_counts_although_the_question_did_not_get_out() {
        let refused = || {
            let (client, server) = UnixStream::pair().unwrap();
            send(&server, &json!({"error":"locked"})).unwrap();
            Mail(client)
        };
        assert_eq!(refused().mailboxes().err().unwrap().to_string(), "locked");
        assert_eq!(
            refused().fill(1, 0, b"a").unwrap_err().to_string(),
            "locked"
        );
        // Without an answer, the reason is that it could not be sent.
        let (client, _) = UnixStream::pair().unwrap();
        let error = Mail(client).drafts().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    }

    #[test]
    fn a_late_answer_is_not_taken_for_the_next_one() {
        let name = format!("aether-late-{}.sock", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let (tell, told) = mpsc::channel();
        thread::spawn(move || {
            let (mut first, _) = listener.accept().unwrap();
            receive(&mut first, 1024, None).unwrap();
            // Once nobody waits for it any more.
            told.recv().unwrap();
            let _ = send(&first, &json!({"stored":true}));
            let (mut second, _) = listener.accept().unwrap();
            receive(&mut second, 1024, None).unwrap();
            send(&second, &json!({"stored":false})).unwrap();
        });
        let mut mail = Mail::open(&path).unwrap();
        let question = json!({"ask":"flag"});
        let late = mail.ask(&question, Some(Duration::from_millis(50)));
        assert_eq!(late.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        tell.send(()).unwrap();
        assert_eq!(mail.get(&question).unwrap(), json!({"stored":false}));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn senders_are_shortened() {
        assert_eq!(name("Jürgen Weiß <j@example.test>"), "Jürgen Weiß");
        assert_eq!(name("\"山田 花子\" <h@example.test>"), "山田 花子");
        assert_eq!(name("j@example.test"), "j@example.test");
        assert_eq!(name(" <j@example.test>"), "j@example.test");
        assert_eq!(name("\"\" <j@example.test"), "j@example.test");
        assert_eq!(name(""), "");
    }

    #[test]
    fn a_long_order_is_read_to_its_end() {
        let (mut mail, server) = scripted(vec![
            json!({"revision":4,"messages":[9,8],"next":[50,8]}),
            json!({"revision":6,"messages":[7],"next":[40,7]}),
            json!({"revision":6,"messages":[],"next":null}),
        ]);
        let order = mail.order(&[1, 2], Sort::Sender).unwrap();
        assert_eq!(order.unread, None);
        assert_eq!((order.revision, order.messages), (4, vec![9, 8, 7]));
        let questions: Vec<_> = server.join().unwrap();
        assert!(questions.iter().all(|question| question["by"] == "sender"));
        let after: Vec<_> = questions
            .iter()
            .map(|question| &question["after"])
            .collect();
        assert_eq!(after, [&json!(null), &json!([50, 8]), &json!([40, 7])]);
    }

    #[test]
    fn unread_counts_span_pages_even_when_moves_hide_a_page() {
        let (mut mail, server) = scripted(vec![
            json!({"revision":1,"messages":[4,3],"unread":1,"next":[4,3]}),
            json!({"revision":1,"messages":[],"unread":0,"next":[3,2]}),
            json!({"revision":1,"messages":[1],"unread":1,"next":null}),
            json!({"revision":1,"messages":[1],"unread":2,"next":null}),
        ]);
        let page = mail.order(&[1], Sort::Newest).unwrap();
        assert_eq!((page.messages, page.unread), (vec![4, 3, 1], Some(2)));
        assert!(mail.order(&[1], Sort::Newest).is_err());
        server.join().unwrap();
    }

    #[test]
    fn a_file_is_read_in_pieces_until_someone_stops_it() {
        let (client, mut server) = UnixStream::pair().unwrap();
        let mut mail = Mail(client);
        let row = Row {
            id: 1,
            account: 2,
            folder: 3,
            remote: "r".into(),
            sender: String::new(),
            subject: String::new(),
            received: 0,
            flags: Vec::new(),
            attached: false,
        };
        let stopper = mail.stopper().unwrap();
        let talk = thread::spawn(move || {
            let hear = |server: &mut UnixStream| -> Value {
                serde_json::from_slice(&receive(server, 1024, None).unwrap()).unwrap()
            };
            let mut asked = vec![hear(&mut server)];
            let file = json!({"name":"a\0","kind":"b","size":null,"part":"p 1","most":9});
            send(&server, &json!({"files":[file]})).unwrap();
            for (next, damaged) in [(json!(5), true), (json!(null), false)] {
                asked.push(hear(&mut server));
                send(&server, &json!({"next":next,"damaged":damaged})).unwrap();
                send_bytes(&server, b"\0\xff").unwrap();
            }
            hear(&mut server);
            drop(stopper);
            asked
        });
        let files = mail.files(&row).unwrap();
        assert_eq!(
            (&*files[0].attachment.name, files[0].most),
            ("a\u{fffd}", 9)
        );
        for (from, next, damaged) in [(0, Some(5), true), (5, None, false)] {
            let piece = mail.piece(&row, &files[0], from).unwrap();
            assert_eq!((&*piece.bytes, piece.next), (&b"\0\xff"[..], next));
            assert_eq!(piece.damaged, damaged);
        }
        assert!(mail.piece(&row, &files[0], 0).is_err());
        let asked = talk.join().unwrap();
        let expected = json!({"ask":"piece","account":2,"folder":3,"remote":"r","part":"p 1",
            "from":5});
        assert_eq!(asked[2], expected);
    }

    #[test]
    fn answers_are_checked_and_carry_no_nul() {
        let row = json!({"id":1,"account":2,"folder":3,"remote":"r","sender":"a\0b",
            "subject":"c\nd","received":3,"flags":["$seen"]});
        let mut wrong = row.clone();
        wrong["received"] = json!("3");
        let (mut mail, server) = scripted(vec![
            json!({"rows":[row]}),
            json!({"rows":[wrong]}),
            json!({"text":null}),
            json!({"text":"\0","state":"cut","html":true,"attachments":[
                {"name":"a\0","kind":"b/c","size":7},{"name":"","kind":"","size":null}]}),
            json!({"text":"","state":"else","html":false,"attachments":[]}),
            json!({"html":null}),
            json!({"html":"<p>\0"}),
            json!({"else":0}),
            json!({"html":1}),
            json!({"error":"busy"}),
            json!({"something":"else"}),
            json!({"stored":true}),
            json!({"stored":true}),
            json!({"stored":false}),
            json!({"stored":false,"folders":0}),
            json!({"undone":false}),
            json!({"stored":true}),
            json!({}),
        ]);
        let rows = mail.rows(&[1]).unwrap();
        assert_eq!(
            (&*rows[0].sender, &*rows[0].subject),
            ("a\u{fffd}b", "c\nd")
        );
        assert!(mail.rows(&[1]).is_err());
        assert_eq!(mail.text(1).unwrap(), None);
        let one = |name: &str, kind: &str, size| Attachment {
            name: name.into(),
            kind: kind.into(),
            size,
        };
        let text = Text {
            text: "\u{fffd}".into(),
            state: State::Cut,
            html: true,
            attachments: vec![one("a\u{fffd}", "b/c", Some(7)), one("", "", None)],
        };
        assert_eq!(mail.text(1).unwrap(), Some(text));
        assert!(mail.text(1).is_err());
        assert_eq!(mail.html(1).unwrap(), None);
        assert_eq!(mail.html(1).unwrap().unwrap(), "<p>\u{fffd}");
        assert!(mail.html(1).is_err());
        assert!(mail.html(1).is_err());
        assert_eq!(mail.change(1).unwrap_err().to_string(), "busy");
        assert!(mail.mailboxes().is_err());
        assert!(mail.flag(&rows[0], STARRED, true).unwrap());
        let mut other = rows[0].clone();
        other.flags.clear();
        assert!(rows[0].is(&other));
        other.remote = "s".into();
        assert!(!rows[0].is(&other));
        for expected in [Moved::Stored, Moved::Gone, Moved::NoFolder(0)] {
            assert_eq!(mail.relocate(&rows[0], TRASH).unwrap(), expected);
        }
        assert!(!mail.take_back(&rows[0]).unwrap());
        assert_eq!(mail.destroy(&rows[0]).unwrap(), Moved::Stored);
        mail.fetch(&rows[0]).unwrap();
        let asked = server.join().unwrap().split_off(11);
        let mut named = json!({"ask":"undo","account":2,"folder":3,"remote":"r"});
        assert_eq!(asked[4], named);
        named["ask"] = json!("destroy");
        assert_eq!(asked[5], named);
        named["ask"] = json!("fetch");
        assert_eq!(asked[6], named);
        (named["ask"], named["to"]) = (json!("move"), json!("trash"));
        assert_eq!(asked[1], named);
        let expected = json!({"ask":"flag","account":2,"folder":3,"remote":"r",
            "flag":"$flagged","on":true});
        assert_eq!(asked[0], expected);
        // The daemon is gone.
        assert!(mail.text(1).is_err());
    }
}
