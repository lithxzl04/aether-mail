//! Questions about mail, on mail.sock. Both directions carry JSON with its length in front, as
//! four big-endian bytes. Only the content of a file is not JSON. It follows its answer in the same
//! way.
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

/// A text of 1 MiB can grow sixfold, because JSON writes control characters as `\u0001`.
const ANSWER: usize = 8 * 1024 * 1024;

/// Errors in an answer about a file: the connection to the server broke, so asking again can help,
/// nobody could ask the server in time, the message or the file is gone, or the server's answer
/// makes no sense.
pub const INTERRUPTED: &str = "interrupted";
pub const UNREACHABLE: &str = "unreachable";
pub const GONE: &str = "gone";
pub const PROTOCOL: &str = "protocol";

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

pub struct Mailboxes {
    pub revision: u64,
    /// The address of each account.
    pub accounts: Vec<(u64, String)>,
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
    /// Newest first.
    pub messages: Vec<i64>,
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

impl Mail {
    pub fn open(path: &Path) -> io::Result<Self> {
        let socket = UnixStream::connect(path)?;
        check_peer(&socket)?;
        Ok(Self(socket))
    }

    fn ask(&mut self, question: &Value, patience: Option<Duration>) -> io::Result<Value> {
        // A daemon that is locked answers at once and closes, so the question may not get out.
        let sent = send(&self.0, question);
        let answer = match receive(&mut self.0, ANSWER, patience) {
            Err(error) => return Err(sent.err().unwrap_or(error)),
            Ok(answer) => serde_json::from_slice::<Value>(&answer)?,
        };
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
                let id = number(account["id"].as_u64())?;
                Ok((id, text(&account["address"])?))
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
    pub fn order(&mut self, mailboxes: &[i64]) -> io::Result<Order> {
        let mut order: Option<Order> = None;
        let mut after = Value::Null;
        loop {
            let question = json!({"ask":"order","mailboxes":mailboxes,"after":after});
            let answer = self.get(&question)?;
            let messages = list(&answer["messages"], |id| number(id.as_i64()))?;
            let (more, next) = (!messages.is_empty(), answer["next"].clone());
            match &mut order {
                // The first revision counts, so a change in between is not missed.
                Some(order) => order.messages.extend(messages),
                None => {
                    let revision = number(answer["revision"].as_u64())?;
                    order = Some(Order { revision, messages });
                }
            }
            if let Some(order) = order.take_if(|_| next.is_null() || !more) {
                return Ok(order);
            }
            after = next;
        }
    }

    /// Up to 200 messages, without those that are gone.
    pub fn rows(&mut self, messages: &[i64]) -> io::Result<Vec<Row>> {
        let answer = self.get(&json!({"ask":"rows","messages":messages}))?;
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
            })
        })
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

    /// The HTML of a message, exactly as its sender wrote it, so nothing in it can be trusted.
    /// `None` if it has to be [fetched](Self::fetch) first.
    pub fn html(&mut self, message: i64) -> io::Result<Option<String>> {
        let answer = self.get(&json!({"ask":"html","message":message}))?;
        match &answer["html"] {
            Value::Null if answer.get("html").is_some() => Ok(None),
            html => text(html).map(Some),
        }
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
        let question = json!({"ask":"files","account":row.account,"folder":row.folder,
            "remote":row.remote});
        let answer = self.ask(&question, None)?;
        list(&answer["files"], |file| {
            Ok(File {
                attachment: attachment(file)?,
                part: file["part"].as_str().ok_or_else(invalid)?.to_owned(),
                most: number(file["most"].as_u64())?,
            })
        })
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
            bytes: receive(&mut self.0, ANSWER, Some(Duration::from_secs(15)))?,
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
    use std::thread;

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
    fn a_long_order_is_read_to_its_end() {
        let (mut mail, server) = scripted(vec![
            json!({"revision":4,"messages":[9,8],"next":[50,8]}),
            json!({"revision":6,"messages":[7],"next":[40,7]}),
            json!({"revision":6,"messages":[],"next":null}),
        ]);
        let order = mail.order(&[1, 2]).unwrap();
        assert_eq!((order.revision, order.messages), (4, vec![9, 8, 7]));
        let after: Vec<_> = server.join().unwrap();
        let after: Vec<_> = after.iter().map(|question| &question["after"]).collect();
        assert_eq!(after, [&json!(null), &json!([50, 8]), &json!([40, 7])]);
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
