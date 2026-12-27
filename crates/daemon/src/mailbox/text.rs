//! Reads mail with `mail-parser` (ADR-0022). Nothing else uses the library, so it can be replaced
//! here. `cargo audit` does not know its security notices, see the decision.
use super::{Body, Parts, label, sender};
use crate::writing::{Letterhead, Person, origin};
use aether_storage::{Attachment, Text};
use mail_parser::{
    AddressList, Encoding, Message, MessageParser, MessagePart, PartFlags, PartKind, PartRole,
    TextList, decoders::html::html_to_text,
};
use std::{num::NonZeroU32, panic::catch_unwind};

/// Longest text and HTML of a message that is kept.
const LONGEST: usize = 1 << 20;
/// Most attachments of a message that are listed.
pub const ATTACHMENTS: usize = 100;

/// What a list shows of a message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Header {
    pub sender: String,
    pub subject: String,
}

/// Reads the From and Subject lines, which may be cut off at the end. `None` if that fails.
pub fn header(lines: &[u8]) -> Option<Header> {
    catch_unwind(|| {
        let Some(mail) = MessageParser::default().parse(lines) else {
            return Header::default();
        };
        let from = mail.from();
        let from = from.iter().flat_map(|list| list.mailboxes());
        let from = from.filter_map(|one| Some((one.name().unwrap_or(""), one.address()?)));
        Header {
            sender: line(&sender(from)),
            subject: line(&label(mail.subject().unwrap_or(""))),
        }
    })
    .ok()
}

/// Reads the text and the list of attachments. `None` if that fails. It can take a while.
pub fn message(body: Body) -> Option<Text> {
    catch_unwind(|| {
        let parts = match body {
            Body::Parts(parts) => parts,
            Body::Raw(bytes, cut) => take_apart(&bytes, cut)?,
        };
        let text = parts.text.into_iter().map(|(text, html)| match html {
            true => html_to_text(&text),
            false => text,
        });
        let text = text.collect::<Vec<_>>().join("\n").replace("\r\n", "\n");
        let odd = |c: char| c.is_control() && !matches!(c, '\n' | '\t');
        let body = text.replace(odd, " ");
        let html = parts.html.join("\n").replace('\0', "\u{fffd}");
        let cut = parts.cut || body.len().max(html.len()) > LONGEST;
        let mut attachments = parts.attachments;
        if attachments.len() > ATTACHMENTS {
            attachments.truncate(ATTACHMENTS);
            attachments[ATTACHMENTS - 1].size = None;
        }
        let attachments = attachments.into_iter().map(tidy).collect();
        Some(Text {
            body: shorten(body),
            html: (!html.is_empty()).then(|| shorten(html)),
            cut,
            attachments,
            origin: origin(&parts.head),
        })
    })
    .ok()
    .flatten()
}

fn take_apart(bytes: &[u8], cut: bool) -> Option<Parts> {
    let mail = MessageParser::default().parse(bytes)?;
    // The part that the end is missing of.
    let last = mail
        .parts()
        .next_back()
        .filter(|_| cut)
        .map(|part| part.id());
    let mut shown = mail.text_body().chain(mail.html_body());
    let cut_text = shown.any(|part| part.text().is_some() && Some(part.id()) == last);
    let text = mail.text_body().filter_map(|part| {
        let html = matches!(part.kind(), PartKind::Html);
        Some((part.text()?.into_owned(), html))
    });
    let html = mail
        .html_body()
        .filter(|part| matches!(part.kind(), PartKind::Html));
    let attachments = enclosed(&mail).map(|part| Attachment {
        size: Some(part.decoded_len() as u64),
        ..described(&part)
    });
    // One more than are kept, to tell that there are more.
    let mut attachments: Vec<_> = attachments.take(ATTACHMENTS + 1).collect();
    let text: Vec<_> = text.collect();
    // A text that is missing altogether may still follow.
    let cut_text = cut_text || cut && text.is_empty();
    if let (true, false, Some(last)) = (cut, cut_text, attachments.last_mut()) {
        last.size = None;
    }
    Some(Parts {
        text,
        html: html
            .filter_map(|part| Some(part.text()?.into_owned()))
            .collect(),
        attachments,
        cut: cut_text,
        head: head(&mail).into(),
    })
}

fn head(mail: &Message<'_>) -> Letterhead {
    let people = |list: Option<AddressList<'_>>| -> Vec<Person> {
        let people = list.iter().flat_map(|list| list.mailboxes());
        let people = people
            .filter_map(|one| Some((one.name().unwrap_or("").to_owned(), one.address()?.into())));
        people.collect()
    };
    let ids = |list: Option<TextList<'_>>| -> Vec<String> {
        list.iter()
            .flat_map(|l| l.iter())
            .map(str::to_owned)
            .collect()
    };
    Letterhead {
        id: mail.message_id().map(str::to_owned),
        references: ids(mail.references()),
        in_reply_to: ids(mail.in_reply_to()),
        reply_to: people(mail.reply_to()),
        from: people(mail.from()),
        to: people(mail.to()),
        cc: people(mail.cc()),
    }
}

/// All that is not shown as text. The library's own list leaves out pictures between the texts, as
/// RFC 8621 wants it, but Aether does not show those.
fn enclosed<'a>(mail: &'a Message<'_>) -> impl Iterator<Item = MessagePart<'a>> {
    // Without the parts of a forwarded message, which is a file itself.
    let parts = mail.root().parts();
    parts.filter(|part| matches!(part.role(), PartRole::Attachment | PartRole::MediaBody))
}

fn group(part: &MessagePart<'_>) -> bool {
    let kind = part.content_type();
    kind.is_some_and(|kind| kind.ctype().eq_ignore_ascii_case("multipart"))
}

/// What the header of a part says about it.
fn described(part: &MessagePart<'_>) -> Attachment {
    Attachment {
        name: part.attachment_name().unwrap_or("").to_owned(),
        kind: part.content_type().map_or_else(
            || "text/plain".to_owned(),
            |kind| format!("{}/{}", kind.ctype(), kind.subtype().unwrap_or("")),
        ),
        size: None,
    }
}

/// Such a sign turns the letters after it around. It can show `gpj.exe` as `exe.jpg`.
pub fn turns(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Without what has no place in a list.
pub fn tidy(one: Attachment) -> Attachment {
    Attachment {
        name: line(&label(&one.name.replace(turns, ""))),
        kind: line(&label(&one.kind)),
        size: one.size,
    }
}

/// The numbers that lead to a part, one for every level (RFC 3501 §6.4.5).
pub type Address = Vec<NonZeroU32>;

/// How a file is found again over IMAP.
#[derive(Debug, PartialEq)]
pub struct Part {
    pub address: Address,
    encoding: Encoding,
}

const ENCODINGS: [(&str, Encoding); 3] = [
    ("base64", Encoding::Base64),
    ("quoted-printable", Encoding::QuotedPrintable),
    ("none", Encoding::None),
];

impl Part {
    /// Such as `base64 2.1`.
    pub fn parse(text: &str) -> Option<Self> {
        let (name, address) = text.split_once(' ')?;
        let (_, encoding) = ENCODINGS.iter().find(|(known, _)| *known == name)?;
        let address = address.split('.').take(ATTACHMENTS + 1);
        let address: Address = address.map(|n| n.parse().ok()).collect::<Option<_>>()?;
        (address.len() <= ATTACHMENTS).then_some(Self {
            address,
            encoding: *encoding,
        })
    }

    pub fn token(&self) -> String {
        let name = ENCODINGS.iter().find(|(_, one)| *one == self.encoding);
        let address: Vec<_> = self.address.iter().map(NonZeroU32::to_string).collect();
        format!(
            "{} {}",
            name.map_or("none", |(name, _)| name),
            address.join(".")
        )
    }

    /// Decodes a piece of the part. Also says how much of it was used, because what only the next
    /// piece completes is left over unless this is the `last`, and whether some of it was damaged.
    pub fn decode(&self, piece: &[u8], last: bool) -> (Vec<u8>, usize, bool) {
        let mut short = false;
        let whole = match self.encoding {
            Encoding::None => piece.len(),
            // Four signs make three bytes.
            Encoding::Base64 => {
                let sign = |c: &u8| c.is_ascii_alphanumeric() || b"+/=".contains(c);
                let odd = piece.iter().filter(|c| sign(c)).count() % 4;
                let mut signs = (0..piece.len()).rev().filter(|at| sign(&piece[*at]));
                short = last && odd > 0;
                match odd {
                    0 => piece.len(),
                    _ if last => piece.len(),
                    odd => signs.nth(odd - 1).unwrap_or(0),
                }
            }
            Encoding::QuotedPrintable if last => piece.len(),
            // A sign can need three letters, and only the end of a line says if blanks before it
            // count.
            Encoding::QuotedPrintable => match piece.iter().rposition(|c| *c == b'\n') {
                Some(at) => at + 1,
                None => {
                    let end = piece.len().saturating_sub(2);
                    let open = piece[end..].iter().position(|c| *c == b'=');
                    open.map_or(piece.len(), |at| end + at)
                }
            },
        };
        // Or a piece of nothing but wrong signs would come again forever.
        let used = if whole == 0 { piece.len() } else { whole };
        let (bytes, damaged) = self.encoding.decode_checked(&piece[..used]);
        (bytes.into_owned(), used, damaged || short)
    }
}

/// An attachment and the information needed to locate it within this message.
#[derive(Debug, PartialEq)]
pub struct Listed {
    pub attachment: Attachment,
    pub part: Part,
    pub cid: Option<String>,
}

pub fn content_id(id: &str) -> Option<String> {
    (!id.is_empty()
        && id.len() <= 512
        && id
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'<' && b != b'>'))
    .then(|| id.to_owned())
}

#[derive(Debug, PartialEq)]
pub struct Found {
    pub files: Vec<Listed>,
    /// Where more can follow. The last one comes first.
    pub next: Vec<Address>,
}

/// Finds the files in the beginning of a message, or in all of it unless it is `cut`. `None` if
/// that fails.
pub fn files(bytes: &[u8], cut: bool) -> Option<Found> {
    catch_unwind(|| {
        let mail = MessageParser::default().parse(bytes)?;
        // Without the parts of a forwarded message, which has numbers of its own.
        let last = mail.root().parts().last().filter(|_| cut);
        // Its header may go on, or what is in it did not even begin.
        let open =
            |part: &MessagePart<'_>| group(part) || part.flags().contains(PartFlags::NO_BLANK_LINE);
        let again = last.as_ref().filter(|part| open(part));
        let files = enclosed(&mail).take(ATTACHMENTS);
        let files = files.filter(|part| again.is_none_or(|again| again.id() != part.id()));
        let files = files.map(|part| {
            let ends = last.as_ref().is_none_or(|last| last.id() != part.id());
            let file = Attachment {
                size: ends.then(|| part.decoded_len() as u64),
                ..described(&part)
            };
            let encoding = part.encoding();
            let address = address(part);
            Listed {
                attachment: tidy(file),
                part: Part { address, encoding },
                cid: part.content_id().and_then(content_id),
            }
        });
        let mut next = Vec::new();
        if let Some(last) = &last {
            let mut address = address(*last);
            if again.is_some() {
                next.push(address.clone());
                address.pop();
            }
            while let Some(after) = beside(&address) {
                next.push(after);
                address.pop();
            }
            next.reverse();
        }
        let files = files.collect();
        Some(Found { files, next })
    })
    .ok()
    .flatten()
}

fn address(part: MessagePart<'_>) -> Address {
    let mut address = Vec::new();
    let mut at = part;
    while let Some(group) = at.parent() {
        let place = group.children().take_while(|one| one.id() != at.id());
        address.extend(NonZeroU32::MIN.checked_add(place.count() as u32));
        at = group;
    }
    // A message without parts is its own first one.
    if address.is_empty() {
        address.push(NonZeroU32::MIN);
    }
    address.reverse();
    address
}

/// The next part on the same level.
pub fn beside(address: &Address) -> Option<Address> {
    let (last, group) = address.split_last()?;
    let mut next = group.to_vec();
    next.push(last.checked_add(1)?);
    Some(next)
}

/// What the header of a single part announces.
pub enum Behind {
    /// More parts.
    Group,
    File(Listed),
    /// Not enough to tell.
    Unnamed,
}

pub fn behind(header: &[u8], address: Address) -> Behind {
    let read = catch_unwind(|| {
        let mail = MessageParser::default().parse(header)?;
        let part = mail.root_part();
        part.content_type()?;
        Some(match group(&part) {
            true => None,
            false => Some(Listed {
                attachment: tidy(described(&part)),
                part: Part {
                    address,
                    encoding: part.encoding(),
                },
                cid: part.content_id().and_then(content_id),
            }),
        })
    });
    match read.ok().flatten() {
        Some(None) => Behind::Group,
        Some(Some(file)) => Behind::File(file),
        None => Behind::Unnamed,
    }
}

/// The bytes, and whether something in them was wrong.
pub fn base64(text: &str) -> (Vec<u8>, bool) {
    let (bytes, damaged) = Encoding::Base64.decode_checked(text.as_bytes());
    (bytes.into_owned(), damaged)
}

fn shorten(mut text: String) -> String {
    text.truncate(text.floor_char_boundary(LONGEST));
    text
}

/// An encoded name can hold line breaks and other signs that have no place in a list.
pub fn line(text: &str) -> String {
    text.replace(char::is_control, " ").trim().to_owned()
}

/// The time in the form of IMAP (`17-Jul-1996 02:44:25 -0700`), in seconds since 1970.
pub fn time(text: &str) -> Option<i64> {
    let date = format!("Date: {}\r\n\r\n", text.replacen('-', " ", 2));
    catch_unwind(|| {
        Some(
            MessageParser::default()
                .parse(date.as_bytes())?
                .date()?
                .to_timestamp(),
        )
    })
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_storage::Origin;

    #[test]
    fn names_and_subjects_are_readable() {
        for (lines, sender, subject) in [
            (
                "From: a@example.test\r\nSubject: plain\r\n\r\n",
                "a@example.test",
                "plain",
            ),
            (
                "Subject: =?utf-8?b?R3LDvMOfZQ==?= =?iso-2022-jp?b?GyRCJDMbKEI=?=\r\n\
                From: =?utf-8?q?J=C3=BCrgen?= <j@example.test>,\r\n \"B, C\" <b@example.test>\r\n",
                "Jürgen <j@example.test>, B, C <b@example.test>",
                "Grüßeこ",
            ),
            // A long line is folded. The name of a header can be written in any case.
            (
                "SUBJECT: one\r\n two\r\n\tthree\r\n\r\n",
                "",
                "one two three",
            ),
            // Without encoding, which many servers let through.
            (
                "From: Jürgen <j@example.test>\nSubject: Grüße\n",
                "Jürgen <j@example.test>",
                "Grüße",
            ),
            // Not allowed in a list, and an address must not look like another one.
            ("Subject: a\0b=?utf-8?q?=0Ac?=\r\n\r\n", "", "a b c"),
            ("Subject: =?utf-8?q?a=0D=0Ab?=\r\n\r\n", "", "a  b"),
            (
                "From: bank@example.test\r@evil.test\r\nSubject: x\r\n\r\n",
                "",
                "x",
            ),
            // Cut off, or nothing there.
            (
                "From: a@example.test\r\nSubject: =?utf-8?q?Gr=C3",
                "a@example.test",
                "=?utf-8?q?Gr=C3",
            ),
            ("\r\n", "", ""),
            ("", "", ""),
        ] {
            let (sender, subject) = (sender.to_owned(), subject.to_owned());
            let expected = Some(Header { sender, subject });
            assert_eq!(header(lines.as_bytes()), expected, "{lines:?}");
        }
        let long = format!("Subject: {}\r\n\r\n", "ü".repeat(3000));
        assert_eq!(header(long.as_bytes()).unwrap().subject, "ü".repeat(512));
    }

    #[test]
    fn the_time_of_the_server_is_read() {
        assert_eq!(time("17-Jul-1996 02:44:25 -0700"), Some(837_596_665));
        assert_eq!(time(" 1-Jan-1970 00:00:01 +0000"), Some(1));
        for wrong in ["", "yesterday", "NIL"] {
            assert_eq!(time(wrong), None, "{wrong}");
        }
    }

    fn raw(mail: &str) -> Option<Text> {
        message(Body::Raw(mail.replace('\n', "\r\n").into(), false))
    }

    #[test]
    fn a_message_is_taken_apart() {
        let mail = "From: a@example.test
Content-Type: multipart/mixed; boundary=m

--m
Content-Type: multipart/alternative; boundary=a

--a
Content-Type: text/plain; charset=iso-8859-1
Content-Transfer-Encoding: quoted-printable

Gr=FC=DFe=07
=00 two
--a
Content-Type: text/html; charset=utf-8

<p>Grüße</p>
--a--
--m
Content-Type: application/pdf
Content-Disposition: attachment; filename*=utf-8''R%C3%BCck%0Ablick%E2%80%AE.pdf
Content-Transfer-Encoding: base64

QUJDREVG
--m
Content-Type: text/plain

The end.
--m--
";
        let found = raw(mail).unwrap();
        assert_eq!(found.body, "Grüße \n  two\nThe end.");
        assert_eq!(found.html.as_deref(), Some("<p>Grüße</p>"));
        let pdf = Attachment {
            name: "Rück blick.pdf".into(),
            kind: "application/pdf".into(),
            size: Some(6),
        };
        assert_eq!((&found.attachments, found.cut), (&vec![pdf.clone()], false));

        // Cut off inside the first part, as when it is long.
        let half = mail.find("=DF").unwrap();
        let cut = message(Body::Raw(mail[..half].into(), true)).unwrap();
        assert_eq!((&*cut.body, cut.html, cut.cut), ("Grü", None, true));
        // Inside the attachment. The text before it is whole, and nothing is known behind it.
        let half = mail.find("REVG").unwrap();
        let cut = message(Body::Raw(mail[..half].into(), true)).unwrap();
        assert_eq!((&*cut.body, cut.cut), ("Grüße \n  two", false));
        assert_eq!(cut.attachments, [Attachment { size: None, ..pdf }]);
        // The same without a text before it, which may still come.
        let file = "Content-Type: application/pdf\n\nabc";
        let cut = message(Body::Raw(file.into(), true)).unwrap();
        assert_eq!((&*cut.body, cut.cut), ("", true));

        // Only HTML. Its text is shown, without scripts.
        let found = raw("Content-Type: text/html\n\n<script>x()</script><b>one</b><p>two").unwrap();
        assert_eq!(
            found.body.split_whitespace().collect::<Vec<_>>(),
            ["one", "two"]
        );
        assert!(found.html.is_some());
        let plain = raw("Subject: x\n\nonly text\n").unwrap();
        assert_eq!((plain.body.trim(), plain.html), ("only text", None));
        assert_eq!(raw(""), None);
    }

    fn numbers(all: &[Address]) -> Vec<String> {
        let one = |address: &Address| {
            let numbers: Vec<_> = address.iter().map(NonZeroU32::to_string).collect();
            numbers.join(".")
        };
        all.iter().map(one).collect()
    }

    #[test]
    fn files_are_found_by_number_and_it_is_known_where_more_can_follow() {
        let mail = "Content-Type: multipart/mixed; boundary=m

--m
Content-Type: multipart/related; boundary=r

--r
Content-Type: text/html

<p>
--r
Content-Type: image/png; name=a.png
Content-ID: <image/1@example.test>
Content-Transfer-Encoding: base64

QUJD
--r--
--m
Content-Type: message/rfc822

Content-Type: multipart/mixed; boundary=f

--f
Content-Type: text/plain

forwarded
--f
Content-Type: application/pdf; name=inner.pdf

1234567890
--f--
--m
Content-Type: text/plain; name=\"b.txt\"
Content-Transfer-Encoding: quoted-printable

=C3=BC
--m--
";
        let look = |until: Option<&str>| {
            let end = until.map_or(mail.len(), |until| mail.find(until).unwrap());
            let found = files(&mail.as_bytes()[..end], until.is_some()).unwrap();
            let file = |Listed {
                            attachment: one,
                            part,
                            cid,
                        }: Listed| {
                if one.name == "a.png" {
                    assert_eq!(cid.as_deref(), Some("image/1@example.test"));
                }
                let size = one.size.map_or("?".into(), |size| size.to_string());
                format!("{} {} {size}", part.token(), one.name)
            };
            let files: Vec<_> = found.files.into_iter().map(file).collect();
            (files.join(", "), numbers(&found.next).join(" "))
        };
        let (a, forwarded, b) = (
            "base64 1.2 a.png 3",
            "none 2 ",
            "quoted-printable 3 b.txt 2",
        );
        let (all, next) = look(None);
        assert!(
            all.starts_with(&format!("{a}, {forwarded}")) && all.ends_with(b),
            "{all}"
        );
        assert_eq!(next, "");
        // In the second text, before anything follows it.
        assert_eq!(look(Some("p>\n--r")), (String::new(), "2 1.2".into()));
        // The number of a part inside the forwarded message would be another one here.
        for inside in ["warded\n--f", "67890"] {
            assert_eq!(
                look(Some(inside)),
                (format!("{a}, {forwarded} ?"), "3".into())
            );
        }
        // The name was not read to its end, or the group has no part yet.
        assert_eq!(look(Some("txt\"")).1, "3");
        assert!(!look(Some("txt\"")).0.contains("b.t"));
        assert_eq!(
            look(Some("--r\nContent-Type: text/html")),
            (String::new(), "1".into())
        );
        // Nothing but a file.
        let found = files(b"Content-Type: a/b; name=c\r\n\r\nlong", true).unwrap();
        assert_eq!(found.files[0].part.token(), "none 1");
        assert_eq!(numbers(&found.next), ["2"]);
    }

    #[test]
    fn pieces_give_the_same_file_however_they_are_cut() {
        let text = "Größe = 1 \r\n".repeat(50);
        let lines = |text: &str, length: usize| {
            let lines = text.as_bytes().chunks(length);
            let lines = lines.map(|line| String::from_utf8_lossy(line).into_owned());
            lines.collect::<Vec<_>>().join("\r\n")
        };
        let quoted = "Gr=C3=B6=C3=9Fe =3D 1=20\r\n".repeat(50);
        // The library only decodes, so this is written out: `abcdefgh` twenty times.
        let encoded = "YWJjZGVmZ2hhYmNkZWZnaGFiY2RlZmdo".repeat(20);
        for (kind, sent, file) in [
            ("none", text.clone(), text.clone()),
            ("quoted-printable", quoted.clone(), text.clone()),
            // One line that never ends.
            ("quoted-printable", "=C3=BCx".repeat(90), "üx".repeat(90)),
            ("base64", lines(&encoded, 7), "abcdefgh".repeat(60)),
            (
                "base64",
                format!("{encoded}YQ=="),
                "abcdefgh".repeat(60) + "a",
            ),
        ] {
            let part = Part::parse(&format!("{kind} 2.1")).unwrap();
            for length in [40, 41, 42, 43, 1000, 10_000] {
                let (mut from, mut whole) = (0, Vec::new());
                loop {
                    let piece = &sent.as_bytes()[from..sent.len().min(from + length)];
                    let last = piece.len() < length;
                    let (bytes, used, damaged) = part.decode(piece, last);
                    assert!(!damaged, "{kind} {length} {from}");
                    whole.extend(bytes);
                    from += used;
                    if last {
                        break;
                    }
                }
                assert_eq!(String::from_utf8_lossy(&whole), file, "{kind} {length}");
            }
        }
        let part = Part::parse("base64 1").unwrap();
        assert_eq!(part.decode(b"QU?JD", true), (b"ABC".to_vec(), 5, true));
        // Cut off, and nothing that could ever be decoded.
        assert!(part.decode(b"QUJDR", true).2);
        assert_eq!(part.decode(b"????", false), (Vec::new(), 4, true));
        for wrong in [
            "",
            "base64",
            "base64 ",
            "base64 0",
            "base64 1..2",
            "x 1",
            "none 1]",
        ] {
            assert_eq!(Part::parse(wrong), None, "{wrong}");
        }
        assert_eq!(
            Part::parse(&format!("none 1{}", ".1".repeat(ATTACHMENTS))),
            None
        );
    }

    #[test]
    fn what_a_reply_needs_is_kept() {
        let mail = raw(
            "From: \"Ann, B.\" <ann@b.test>\nReply-To: list@b.test, =?utf-8?q?J=C3=BC?=\n \
            <j@b.test>\nTo: team: x@b.test, Y <y@b.test>;, z@b.test\nCc: undisclosed:;\n\
            Message-ID:\n <id@b.test>\nReferences: <1@b.test>\n\t<2@b.test> <3 4@b.test>\n\
            In-Reply-To: <2@b.test>\n\nHi\n",
        );
        let expected = Origin {
            id: "id@b.test".into(),
            references: "1@b.test 2@b.test".into(),
            author: "list@b.test, Jü <j@b.test>".into(),
            to: "x@b.test, Y <y@b.test>, z@b.test".into(),
            cc: String::new(),
        };
        assert_eq!(mail.unwrap().origin, expected);
        let old = raw("From: ann@b.test\nIn-Reply-To: <2@b.test>\n\nHi\n").unwrap();
        let expected = Origin {
            references: "2@b.test".into(),
            author: "ann@b.test".into(),
            ..Origin::default()
        };
        assert_eq!(old.origin, expected);
        // A lone carriage return in an ID passes the parser (D50).
        let odd = "From: a@b.test\r\nMessage-ID: <a@b.test\rBcc: x@b.test>\r\n\r\nHi";
        let odd = message(Body::Raw(odd.into(), false)).unwrap();
        assert_eq!(odd.origin.id, "");
    }

    #[test]
    fn what_the_server_took_apart_is_treated_alike() {
        let parts = Parts {
            text: vec![("a\r\nb\0".into(), false), ("<p>c</p>".into(), true)],
            html: vec!["<p>\0</p>".into()],
            cut: true,
            ..Parts::default()
        };
        let found = message(Body::Parts(parts)).unwrap();
        assert_eq!(found.body.trim_end(), "a\nb \nc");
        assert_eq!(found.html.as_deref(), Some("<p>\u{fffd}</p>"));
        assert!(found.cut);
        assert_eq!(
            message(Body::Parts(Parts::default())),
            Some(Text::default())
        );
    }

    #[test]
    fn a_huge_message_is_kept_in_part() {
        let long = "ü".repeat(LONGEST);
        let one = Attachment {
            name: long.clone(),
            kind: "a/b".into(),
            size: Some(1),
        };
        for (parts, body, files) in [
            (
                Parts {
                    text: vec![(format!("x{long}"), false)],
                    ..Parts::default()
                },
                LONGEST - 1,
                0,
            ),
            (
                Parts {
                    attachments: vec![one; ATTACHMENTS + 1],
                    ..Parts::default()
                },
                0,
                ATTACHMENTS,
            ),
        ] {
            let found = message(Body::Parts(parts)).unwrap();
            assert_eq!((found.body.len(), found.attachments.len()), (body, files));
            assert_eq!(found.cut, files == 0);
            assert!(found.attachments.iter().all(|a| a.name.len() == 1024));
            let sizes = found.attachments.iter().map(|a| a.size.is_some());
            assert!(sizes.eq((1..=files).map(|n| n < ATTACHMENTS)));
        }
        // Nested as deep as fits, on the small stack of a thread.
        let mut deep = String::new();
        for n in 0..5000 {
            deep += &format!("Content-Type: multipart/mixed; boundary=b{n}\r\n\r\n--b{n}\r\n");
        }
        let thread = std::thread::Builder::new().stack_size(2 << 20);
        let read = thread.spawn(move || message(Body::Raw(deep.into(), true)));
        assert!(read.unwrap().join().unwrap().is_some());
    }
}
