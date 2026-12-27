//! Turns what the user typed into a message, and a message into the beginning of a reply
//! (ADR-0026). Whatever comes from the other message was written by a stranger.
use crate::mailbox::text::turns;
use aether_storage::{Draft, Origin, Row, Saved, Sender, Shown, State};
use lettre::{
    Address,
    message::{
        Attachment, Mailbox, Mailboxes, Message, MultiPart, SinglePart,
        header::{self, ContentType, Header, HeaderName, HeaderValue},
    },
};
use mail_parser::DateTime;
use std::{
    collections::HashSet,
    fmt::Write,
    time::{Duration, SystemTime},
};

/// Longest Message-ID that is copied into a reply, and all of them together. A line may have 998
/// bytes, and old servers cut longer ones.
const LONGEST_ID: usize = 250;
const REFERENCES: usize = 900;
/// Longest line of addresses that is taken from another message.
const LINE: usize = 60 << 10;
/// How much of a message is quoted.
const QUOTE: usize = 256 << 10;

/// A name, or nothing, and an address.
pub type Person = (String, String);

/// Why a draft cannot be sent.
#[derive(Debug, PartialEq, Eq)]
pub enum Unfit {
    /// This is no address.
    Address(String),
    Nobody,
    /// A file did not arrive completely.
    File,
    /// The message or the number of its recipients.
    TooLarge,
    /// Its account is gone, or the builder refused it.
    Other,
}

/// A finished message and its envelope.
pub struct Letter {
    pub sender: String,
    pub recipients: Vec<String>,
    pub message: Vec<u8>,
}

fn address(text: &str) -> Option<&str> {
    // Aether has no way yet to write other ones as the servers want them.
    let plain = text.bytes().all(|b| b.is_ascii_graphic());
    (plain && text.parse::<Address>().is_ok()).then_some(text)
}

/// The parts between commas or semicolons, except inside quotes and brackets.
fn split(line: &str) -> impl Iterator<Item = &str> {
    let (mut quoted, mut escaped, mut inside) = (false, false, false);
    let parts = line.split(move |c| {
        let plain = !std::mem::take(&mut escaped);
        match c {
            '\\' if quoted && plain => escaped = true,
            '"' if plain => quoted = !quoted,
            '<' if !quoted => inside = true,
            '>' if !quoted => inside = false,
            ',' | ';' => return !quoted && !inside,
            _ => {}
        }
        false
    });
    parts.map(str::trim).filter(|part| !part.is_empty())
}

fn person(part: &str) -> Option<Person> {
    let Some((name, rest)) = part
        .strip_suffix('>')
        .and_then(|part| part.rsplit_once('<'))
    else {
        return Some((String::new(), address(part)?.to_owned()));
    };
    let name = name.trim();
    let name = match name
        .strip_prefix('"')
        .and_then(|name| name.strip_suffix('"'))
    {
        Some(quoted) => {
            let mut escaped = false;
            let mut keep = |c: &char| {
                escaped = *c == '\\' && !escaped;
                !escaped
            };
            quoted.chars().filter(|c| keep(c)).collect()
        }
        None => name.to_owned(),
    };
    Some((name, address(rest.trim())?.to_owned()))
}

/// Reads a line of addresses completely, or names the first part that is none. `lettre` can read
/// such a line too, but silently leaves out what it does not understand.
pub fn people(line: &str) -> Result<Vec<Person>, String> {
    let line = line.replace(char::is_control, " ");
    split(&line)
        .map(|part| person(part).ok_or_else(|| part.to_owned()))
        .collect()
}

/// The line that [`people`] reads. Leaves out what is no address, and stops before it gets too long.
pub fn line(people: &[Person]) -> String {
    let mut line = String::new();
    for (name, address) in people {
        let Some(address) = self::address(address) else {
            continue;
        };
        let name = name.replace(char::is_control, " ").replace(turns, "");
        let one = match name.trim() {
            "" => address.to_owned(),
            name if name.contains(['"', '\\', ',', ';', '<', '>', '(', ')', '@', ':']) => {
                let name = name.replace('\\', "\\\\").replace('"', "\\\"");
                format!("\"{name}\" <{address}>")
            }
            name => format!("{name} <{address}>"),
        };
        if line.len() + one.len() > LINE {
            break;
        }
        let comma = if line.is_empty() { "" } else { ", " };
        let _ = write!(line, "{comma}{one}");
    }
    line
}

fn key(address: &str) -> String {
    address.to_ascii_lowercase()
}

/// Without these addresses. A line that cannot be read stays as it is.
pub fn without(typed: &str, addresses: &[String]) -> String {
    let gone: HashSet<_> = addresses.iter().map(|one| key(one)).collect();
    match people(typed) {
        Ok(mut people) => {
            people.retain(|(_, address)| !gone.contains(&key(address)));
            line(&people)
        }
        Err(_) => typed.to_owned(),
    }
}

/// A Message-ID without its brackets, if it is harmless. It is copied into a header, so a line
/// break or a space in it could begin something else (D50).
fn id(text: &str) -> Option<&str> {
    let harmless = |b: u8| b.is_ascii_graphic() && !matches!(b, b'<' | b'>');
    (!text.is_empty() && text.len() <= LONGEST_ID && text.bytes().all(harmless)).then_some(text)
}

/// What a server or the parser says about a message.
#[derive(Debug, Default, PartialEq)]
pub struct Letterhead {
    pub id: Option<String>,
    pub references: Vec<String>,
    pub in_reply_to: Vec<String>,
    pub reply_to: Vec<Person>,
    pub from: Vec<Person>,
    pub to: Vec<Person>,
    pub cc: Vec<Person>,
}

/// What a reply will need of it, without anything odd.
pub fn origin(head: &Letterhead) -> Origin {
    let mut references = String::new();
    // Some programs only name the message that they answer (RFC 5322 §3.6.4).
    let before = match (&*head.references, &*head.in_reply_to) {
        ([], [one]) => std::slice::from_ref(one),
        (references, _) => references,
    };
    for one in before.iter().filter_map(|one| id(one)) {
        let space = if references.is_empty() { "" } else { " " };
        let _ = write!(references, "{space}{one}");
    }
    let to = line(&head.reply_to);
    Origin {
        id: head.id.as_deref().and_then(id).unwrap_or("").to_owned(),
        references: shorten(&references),
        author: if to.is_empty() { line(&head.from) } else { to },
        to: line(&head.to),
        cc: line(&head.cc),
    }
}

/// Keeps the first ID, which names the conversation, and the newest ones.
fn shorten(references: &str) -> String {
    let mut ids: Vec<_> = references.split(' ').filter_map(id).collect();
    let long = |ids: &[&str]| ids.iter().map(|id| id.len() + 3).sum::<usize>() > REFERENCES;
    let mut second = 1;
    while long(&[&ids[..ids.len().min(1)], &ids[second.min(ids.len())..]].concat()) {
        second += 1;
    }
    ids.drain(1.min(ids.len())..second.min(ids.len()));
    ids.join(" ")
}

/// Who gets the answer to a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Sender,
    All,
    Forward,
}

/// `None` if the server did not say when.
fn day(received: i64) -> Option<String> {
    let date = (received != 0).then(|| DateTime::from_timestamp(received))?;
    Some(format!(
        "{:04}-{:02}-{:02}",
        date.year, date.month, date.day
    ))
}

/// `Re: ` in front of a subject, but not twice.
fn prefixed(prefix: &str, subject: &str) -> String {
    let subject = subject.trim();
    let start = subject.get(..prefix.len());
    let there = start.is_some_and(|start| start.eq_ignore_ascii_case(prefix));
    match there {
        true => subject.to_owned(),
        false => format!("{prefix} {subject}"),
    }
}

/// A subject without what programs put in front of it when they answer or forward.
pub fn topic(subject: &str) -> &str {
    let mut topic = subject.trim();
    // English, and what German and Scandinavian programs write.
    while let Some((prefix, rest)) = topic.split_once(':')
        && ["re", "fwd", "fw", "aw", "wg", "sv", "vs"]
            .iter()
            .any(|one| prefix.trim_end().eq_ignore_ascii_case(one))
    {
        topic = rest.trim_start();
    }
    topic
}

/// The beginning of a reply. `senders` are the user's own accounts. Without `origin` it goes to
/// whom the list names, and stands outside the conversation.
pub fn answer(
    row: &Row,
    shown: &Shown,
    origin: Option<&Origin>,
    senders: &[Sender],
    how: Answer,
) -> Draft {
    let envelope = &row.envelope;
    let read = |line: &str| people(line).unwrap_or_default();
    // The list has no quotes around a name with a comma.
    let author: Vec<_> = split(&envelope.sender).filter_map(person).collect();
    let listed = Origin {
        author: line(&author),
        ..Origin::default()
    };
    let origin = origin.unwrap_or(&listed);
    let readable = matches!(shown.state, State::Whole | State::Cut);
    let text = if readable { &*shown.text } else { "" };
    let text = text[..text.floor_char_boundary(QUOTE)].trim_end();
    let day = day(envelope.received);
    let mut draft = Draft {
        account: row.account,
        ..Draft::default()
    };
    if how == Answer::Forward {
        draft.subject = prefixed("Fwd:", &envelope.subject);
        let (author, subject) = (&envelope.sender, &envelope.subject);
        draft.body = "\n\n---------- Forwarded message ----------\n".to_owned();
        let day = day.unwrap_or_default();
        for (name, value) in [("From", author), ("Date", &day), ("Subject", subject)] {
            if !value.is_empty() {
                let _ = writeln!(draft.body, "{name}: {value}");
            }
        }
        if !origin.to.is_empty() {
            let _ = writeln!(draft.body, "To: {}", origin.to);
        }
        let _ = writeln!(draft.body, "\n{text}");
        return draft;
    }
    let own: HashSet<_> = senders.iter().map(|sender| key(&sender.address)).collect();
    let mine = |people: &[Person]| people.iter().any(|(_, one)| own.contains(&key(one)));
    let mut to = read(&origin.author);
    // The user goes on with a mail of their own.
    if mine(&to) && !origin.to.is_empty() {
        to = read(&origin.to);
    }
    if how == Answer::All {
        let mut seen: HashSet<_> = to.iter().map(|(_, one)| key(one)).collect();
        seen.extend(own);
        let mut others = read(&origin.to);
        others.extend(read(&origin.cc));
        others.retain(|(_, one)| seen.insert(key(one)));
        draft.cc = line(&others);
    }
    draft.to = line(&to);
    draft.subject = prefixed("Re:", &envelope.subject);
    draft.answers.clone_from(&origin.id);
    draft.references = shorten(&format!("{} {}", origin.references, origin.id));
    if readable {
        let on = day.map_or(String::new(), |day| format!("On {day}, "));
        let _ = write!(draft.body, "\n\n{on}{} wrote:\n", envelope.sender);
        for quoted in text.lines() {
            // One more level of what is quoted already needs no space.
            let space = if quoted.starts_with('>') { "" } else { " " };
            let _ = writeln!(draft.body, ">{space}{quoted}");
        }
    }
    draft
}

/// `References` and `In-Reply-To` as they are, folded between two IDs. All of them are plain ASCII.
macro_rules! ids {
    ($header:ident, $name:literal) => {
        #[derive(Clone)]
        struct $header(String);
        impl Header for $header {
            fn name() -> HeaderName {
                HeaderName::new_from_ascii_str($name)
            }
            fn parse(ids: &str) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
                Ok(Self(ids.to_owned()))
            }
            fn display(&self) -> HeaderValue {
                HeaderValue::dangerous_new_pre_encoded(
                    Self::name(),
                    self.0.clone(),
                    self.0.replace(' ', "\r\n "),
                )
            }
        }
    };
}
ids!(References, "References");
ids!(InReplyTo, "In-Reply-To");

fn bracketed(ids: &str) -> String {
    let ids = ids.split(' ').filter_map(id).map(|id| format!("<{id}>"));
    ids.collect::<Vec<_>>().join(" ")
}

/// Builds the message of a draft. `content` reads one of its files, and `nonce` is part of its
/// Message-ID. The recipients of a blind copy are only in the envelope.
pub fn build<E: From<Unfit>>(
    saved: &Saved,
    sender: &Sender,
    now: Duration,
    nonce: [u8; 16],
    mut content: impl FnMut(i64) -> Result<Vec<u8>, E>,
) -> Result<Letter, E> {
    let draft = &saved.draft;
    if saved.files.iter().any(|file| !file.whole) {
        return Err(Unfit::File.into());
    }
    let mut seen = HashSet::new();
    let mut recipients = Vec::new();
    let mut read = |line: &str| -> Result<Mailboxes, Unfit> {
        let people = people(line).map_err(Unfit::Address)?;
        let people = people.into_iter().filter(|(_, one)| seen.insert(key(one)));
        let mut list = Mailboxes::new();
        for (name, address) in people {
            let parsed = address.parse();
            let parsed = parsed.map_err(|_| Unfit::Address(address.clone()))?;
            recipients.push(address);
            list.push(Mailbox::new((!name.is_empty()).then_some(name), parsed));
        }
        Ok(list)
    };
    let (to, cc, _) = (read(&draft.to)?, read(&draft.cc)?, read(&draft.bcc)?);
    if recipients.is_empty() {
        return Err(Unfit::Nobody.into());
    }
    let own = || Unfit::Address(sender.address.clone());
    let from: Address = address(&sender.address)
        .and_then(|one| one.parse().ok())
        .ok_or_else(own)?;
    let mut message_id = String::from("<");
    for byte in nonce {
        let _ = write!(message_id, "{byte:02x}");
    }
    let _ = write!(message_id, "@{}>", from.domain());
    let name = sender.name.trim();
    let mut message = Message::builder()
        .from(Mailbox::new(
            (!name.is_empty()).then(|| name.to_owned()),
            from,
        ))
        .subject(draft.subject.replace(char::is_control, " ").trim())
        .date(SystemTime::UNIX_EPOCH + now)
        .message_id(Some(message_id));
    // An empty list would be a header without a value.
    if to.iter().next().is_some() {
        message = message.mailbox(header::To::from(to));
    }
    if cc.iter().next().is_some() {
        message = message.mailbox(header::Cc::from(cc));
    }
    let (answers, references) = (bracketed(&draft.answers), bracketed(&draft.references));
    if !answers.is_empty() {
        message = message.header(InReplyTo(answers));
    }
    if !references.is_empty() {
        message = message.header(References(references));
    }
    let odd = |c: char| c.is_control() && !matches!(c, '\n' | '\t');
    let body = draft.body.replace("\r\n", "\n").replace('\r', "\n");
    let text = SinglePart::plain(body.replace(odd, " "));
    let built = if saved.files.is_empty() {
        message.singlepart(text)
    } else {
        let mut parts = MultiPart::mixed().singlepart(text);
        for file in &saved.files {
            // A message inside a message may not be encoded, and `lettre` would do that.
            let kind = Some(&*file.kind)
                .filter(|kind| !kind.starts_with("message/") && !kind.starts_with("multipart/"));
            let kind = kind.and_then(|kind| ContentType::parse(kind).ok());
            let kind = kind.map_or_else(|| ContentType::parse("application/octet-stream"), Ok);
            let part = Attachment::new(file.name.replace(char::is_control, " "))
                .body(content(file.id)?, kind.map_err(|_| Unfit::Other)?);
            parts = parts.singlepart(part);
        }
        message.multipart(parts)
    };
    Ok(Letter {
        sender: sender.address.clone(),
        recipients,
        message: built.map_err(|_| Unfit::Other)?.formatted(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_storage::{DraftFile, Envelope};
    use mail_parser::MessageParser;

    const NOW: Duration = Duration::from_secs(1_798_000_000);

    fn me(address: &str) -> Sender {
        Sender {
            account: 7,
            address: address.into(),
            name: "Zoë \"Z\" Q".into(),
            copies: None,
        }
    }

    fn saved(draft: Draft, files: Vec<DraftFile>) -> Saved {
        Saved {
            draft,
            revision: 1,
            files,
        }
    }

    fn write(draft: Draft) -> Result<Letter, Unfit> {
        let none = |_| -> Result<Vec<u8>, Unfit> { unreachable!() };
        build(
            &saved(draft, vec![]),
            &me("z@example.test"),
            NOW,
            [1; 16],
            none,
        )
    }

    fn head(message: &[u8]) -> String {
        let text = String::from_utf8(message.to_vec()).unwrap();
        text.split_once("\r\n\r\n").unwrap().0.to_owned()
    }

    /// The names of all headers, without the folded lines.
    fn names(head: &str) -> Vec<&str> {
        let lines = head
            .split("\r\n")
            .filter(|line| !line.starts_with([' ', '\t']));
        lines.map(|line| line.split_once(':').unwrap().0).collect()
    }

    #[test]
    fn a_line_of_addresses_is_read_completely_or_not_at_all() {
        let read = |line| people(line).unwrap();
        let person = |name: &str, address: &str| (name.to_owned(), address.to_owned());
        assert_eq!(read(" , ;"), []);
        let expected = [
            person("", "a@b.test"),
            person("Müller, Jörg", "j@b.test"),
            person("O'Neil \"x\\y\" <z>", "o@b.test"),
            person("c d", "c@b.test"),
            person("", "e@b.test"),
        ];
        let typed = "a@b.test, \"Müller, Jörg\" <j@b.test>; \
            \"O'Neil \\\"x\\\\y\\\" <z>\" < o@b.test >,c d<c@b.test>,\n<e@b.test>,";
        assert_eq!(read(typed), expected);
        // What is written down is read the same way.
        assert_eq!(read(&line(&expected)), expected);

        for (typed, wrong) in [
            ("a@b.test, bob", "bob"),
            ("a@b.test b@c.test", "a@b.test b@c.test"),
            ("Bob <bob>", "Bob <bob>"),
            ("Bob <a@b.test", "Bob <a@b.test"),
            ("\"Bob, a@b.test", "\"Bob, a@b.test"),
            ("a@b\0.test", "a@b\0.test"),
            ("ü@b.test", "ü@b.test"),
            ("<a@b.test> x", "<a@b.test> x"),
            ("team: a@b.test", "team: a@b.test"),
        ] {
            assert_eq!(
                people(typed),
                Err(wrong.replace('\0', " ").trim().to_owned()),
                "{typed}"
            );
        }
        assert_eq!(
            without("A <A@b.test>, c@b.test", &["a@B.test".into()]),
            "c@b.test"
        );
        assert_eq!(
            without("a@b.test, c@", &["a@b.test".into()]),
            "a@b.test, c@"
        );
    }

    #[test]
    fn a_message_has_these_headers_and_no_others() {
        let draft = Draft {
            to: "Jörg <j@b.test>, a@b.test".into(),
            cc: "A@b.test, c@b.test".into(),
            bcc: "secret@b.test, C@b.test".into(),
            subject: "Grüße\r\nBcc: x@b.test".into(),
            body: "one\ntwo\r\nthree\rfour\0 ü\n.\n".into(),
            answers: "id@b.test".into(),
            references: "first@b.test id@b.test".into(),
            ..Draft::default()
        };
        let letter = write(draft).unwrap();
        assert_eq!(letter.sender, "z@example.test");
        // Everybody once.
        let all = ["j@b.test", "a@b.test", "c@b.test", "secret@b.test"];
        assert_eq!(letter.recipients, all);
        let head = head(&letter.message);
        let mut found = names(&head);
        found.sort_unstable();
        let expected = [
            "Cc",
            "Content-Transfer-Encoding",
            "Content-Type",
            "Date",
            "From",
            "In-Reply-To",
            "MIME-Version",
            "Message-ID",
            "References",
            "Subject",
            "To",
        ];
        assert_eq!(found, expected);
        assert!(!head.contains("secret"));
        assert!(head.contains(&format!(
            "Message-ID: <{}@example.test>\r\n",
            "01".repeat(16)
        )));
        assert!(head.contains("In-Reply-To: <id@b.test>\r\n"));
        assert!(head.contains("References: <first@b.test>\r\n <id@b.test>\r\n"));
        assert!(head.contains("+0000"));

        let mail = MessageParser::default().parse(&letter.message).unwrap();
        assert_eq!(mail.subject(), Some("Grüße  Bcc: x@b.test"));
        let text = mail.body_text(0).unwrap().replace("\r\n", "\n");
        assert_eq!(text.trim_end(), "one\ntwo\nthree\nfour  ü\n.");
        let from = mail.from().unwrap().first().unwrap();
        assert_eq!(from.name(), Some("Zoë \"Z\" Q"));
        assert_eq!(from.address(), Some("z@example.test"));
    }

    #[test]
    fn nothing_from_a_stranger_begins_a_header() {
        let long = format!("{}@b.test", "x".repeat(LONGEST_ID));
        let evil = [
            "a@b\r\nBcc: x@b.test",
            "a@b\rBcc: x@b.test",
            "a@b\nBcc:x@b.test",
            "a@b> <c@b.test",
            "a b@b.test",
            "a@b\0",
            "ü@b.test",
            "",
            &long,
        ];
        let person = (
            "N\r\nBcc: x@b.test".to_owned(),
            "x@b.test\r\nBcc: y@b.test".to_owned(),
        );
        let named = (
            "N\r\nBcc: x@b.test\u{202e}".to_owned(),
            "good@b.test".to_owned(),
        );
        for id in evil {
            let found = origin(&Letterhead {
                id: Some(id.to_owned()),
                references: vec![id.to_owned(), "good@b.test".into()],
                in_reply_to: vec![],
                reply_to: vec![person.clone(), named.clone()],
                from: vec![person.clone()],
                to: vec![person.clone()],
                cc: vec![named.clone()],
            });
            assert_eq!((&*found.id, &*found.references), ("", "good@b.test"));
            assert_eq!(found.author, "\"N  Bcc: x@b.test\" <good@b.test>");
            assert_eq!(found.to, "");
            // Even if the profile had one of them.
            let letter = write(Draft {
                to: "a@b.test".into(),
                answers: id.into(),
                references: id.into(),
                ..Draft::default()
            });
            let message = letter.unwrap().message;
            let head = head(&message);
            assert!(!names(&head).contains(&"Bcc"), "{head}");
            assert!(!head.contains(['\0', 'ü']) && head.replace("\r\n", "").find('\r').is_none());
        }
    }

    #[test]
    fn a_long_conversation_keeps_its_first_and_its_newest_ids() {
        let ids: Vec<_> = (0..500).map(|n| format!("{n}@long.example.test")).collect();
        let head = Letterhead {
            references: ids,
            ..Letterhead::default()
        };
        let kept = origin(&head).references;
        assert!((REFERENCES - 60..=REFERENCES).contains(&bracketed(&kept).len()));
        assert!(kept.starts_with("0@long.example.test 4"));
        assert!(kept.ends_with(" 499@long.example.test"));
        assert_eq!(shorten(""), "");
        let answered = |ids: &[&str]| {
            origin(&Letterhead {
                in_reply_to: ids.iter().map(|id| id.to_string()).collect(),
                ..Letterhead::default()
            })
        };
        assert_eq!(answered(&["a@b"]).references, "a@b");
        assert_eq!(answered(&["a@b", "c@d"]).references, "");
    }

    #[test]
    fn a_long_domain_keeps_the_id_in_one_line() {
        // `submission.rs` reads it back, and wants it unfolded.
        let domain = [["d"; 60].concat(), ["e"; 60].concat(), "test".into()].join(".");
        let none = |_| -> Result<Vec<u8>, Unfit> { unreachable!() };
        let draft = Draft {
            to: "a@b.test".into(),
            ..Draft::default()
        };
        let sender = me(&format!("z@{domain}"));
        let letter = build(&saved(draft, vec![]), &sender, NOW, [255; 16], none).unwrap();
        let expected = format!("Message-ID: <{}@{domain}>\r\n", "ff".repeat(16));
        assert!(
            head(&letter.message).contains(&expected),
            "{}",
            head(&letter.message)
        );
    }

    #[test]
    fn files_arrive_as_they_were() {
        let file = |id, name: &str, kind: &str| DraftFile {
            id,
            name: name.into(),
            kind: kind.into(),
            size: 0,
            whole: true,
        };
        let files = vec![
            file(0, "a\r\nBcc: x@b.test\".txt", "text/plain"),
            file(1, "Größe ü.pdf", "application/pdf"),
            file(2, "../../x", "no kind\r\nBcc: x@b.test"),
            file(3, "m.eml", "message/rfc822"),
            file(4, "", "multipart/mixed; boundary=x"),
        ];
        let contents: Vec<Vec<u8>> = vec![
            b"a\nb\r\nc\r".into(),
            (0..=255).cycle().take(9000).collect(),
            vec![],
            b"Subject: x\r\n\r\ny".into(),
            b"--x\r\n".into(),
        ];
        let draft = Draft {
            to: "a@b.test".into(),
            body: "text".into(),
            ..Draft::default()
        };
        let mut whole = saved(draft, files);
        let read = |id: i64| -> Result<_, Unfit> { Ok(contents[id as usize].clone()) };
        let letter = build(&whole, &me("z@example.test"), NOW, [1; 16], read).unwrap();
        assert!(!names(&head(&letter.message)).contains(&"Bcc"));
        assert!(!letter.message.windows(6).any(|part| part == b"\r\nBcc:"));
        let mail = MessageParser::default().parse(&letter.message).unwrap();
        assert_eq!(mail.body_text(0).unwrap().trim_end(), "text");
        let found: Vec<_> = mail.attachments().collect();
        assert_eq!(found.len(), contents.len());
        for (part, content) in found.iter().zip(&contents) {
            assert_eq!(&*part.decoded(), &**content);
        }
        assert_eq!(found[1].attachment_name(), Some("Größe ü.pdf"));

        whole.files[1].whole = false;
        let unfinished = build(&whole, &me("z@example.test"), NOW, [1; 16], read);
        assert_eq!(unfinished.err(), Some(Unfit::File));
    }

    #[test]
    fn what_cannot_be_sent_is_named() {
        let to = |to: &str| {
            write(Draft {
                to: to.into(),
                ..Draft::default()
            })
        };
        assert_eq!(to(" ").err(), Some(Unfit::Nobody));
        assert_eq!(
            to("a@b.test, bob").err(),
            Some(Unfit::Address("bob".into()))
        );
        assert!(to("a@b.test").is_ok());
        let none = |_| -> Result<Vec<u8>, Unfit> { unreachable!() };
        let draft = saved(
            Draft {
                to: "a@b.test".into(),
                ..Draft::default()
            },
            vec![],
        );
        let wrong = build(&draft, &me("nobody"), NOW, [1; 16], none).err();
        assert_eq!(wrong, Some(Unfit::Address("nobody".into())));
    }

    #[test]
    fn a_reply_goes_to_the_right_people() {
        let row = Row {
            id: 1,
            account: 7,
            folder: 1,
            remote: "1".into(),
            attached: false,
            envelope: Envelope {
                sender: "Ann, B. <ann@b.test>".into(),
                subject: "re: Plan".into(),
                received: 86_400,
            },
            flags: Default::default(),
        };
        let shown = Shown {
            text: "Hi\n> older\n\nBye\n\n".into(),
            state: State::Whole,
            html: false,
            attachments: vec![],
        };
        let mut origin = Origin {
            id: "3@b.test".into(),
            references: "1@b.test 2@b.test".into(),
            author: "List <list@b.test>".into(),
            to: "Me <ME@example.test>, bob@b.test, LIST@b.test".into(),
            cc: "bob@B.test, Cy <cy@b.test>, other@example.test".into(),
        };
        let senders = [me("me@example.test"), me("other@example.test")];
        let reply = answer(&row, &shown, Some(&origin), &senders, Answer::Sender);
        assert_eq!((&*reply.to, &*reply.cc), ("List <list@b.test>", ""));
        assert_eq!((reply.account, &*reply.subject), (7, "re: Plan"));
        assert_eq!(reply.answers, "3@b.test");
        assert_eq!(reply.references, "1@b.test 2@b.test 3@b.test");
        let quote = "\n\nOn 1970-01-02, Ann, B. <ann@b.test> wrote:\n> Hi\n>> older\n> \n> Bye\n";
        assert_eq!(reply.body, quote);
        let all = answer(&row, &shown, Some(&origin), &senders, Answer::All);
        assert_eq!(all.to, "List <list@b.test>");
        assert_eq!(all.cc, "bob@b.test, Cy <cy@b.test>");
        // To go on with a mail of one's own does not mean to write to oneself.
        origin.author = "me@example.test".into();
        origin.to = "bob@b.test".into();
        let own = answer(&row, &shown, Some(&origin), &senders, Answer::All);
        assert_eq!((&*own.to, &*own.cc), ("bob@b.test", "Cy <cy@b.test>"));

        let forward = answer(&row, &shown, Some(&origin), &senders, Answer::Forward);
        assert_eq!((&*forward.to, &*forward.subject), ("", "Fwd: re: Plan"));
        assert_eq!((&*forward.answers, &*forward.references), ("", ""));
        assert!(
            forward
                .body
                .contains("\nDate: 1970-01-02\nSubject: re: Plan\nTo: bob@b.test\n")
        );
        assert!(forward.body.ends_with("\n\nHi\n> older\n\nBye\n"));

        // Without what a reply needs it goes to whom the list names.
        let mut plain = row;
        plain.envelope.received = 0;
        let reply = answer(&plain, &shown, None, &senders, Answer::Sender);
        assert_eq!((&*reply.to, &*reply.answers), ("B. <ann@b.test>", ""));
        assert_eq!(reply.references, "");
        assert!(reply.body.starts_with("\n\nAnn, B. <ann@b.test> wrote:\n"));
        let unread = Shown {
            state: State::Unreadable,
            ..shown
        };
        let reply = answer(&plain, &unread, None, &senders, Answer::Sender);
        assert_eq!(reply.body, "");
    }
}
