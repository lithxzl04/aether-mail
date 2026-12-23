//! Reads mail with `mail-parser` (ADR-0022). Nothing else uses the library, so it can be replaced
//! here. `cargo audit` does not know its security notices, see the decision.
use super::{Body, Parts, label, sender};
use aether_storage::{Attachment, Text};
use mail_parser::{MessageParser, PartKind, decoders::html::html_to_text};
use std::panic::catch_unwind;

/// Longest text and HTML of a message that is kept.
const LONGEST: usize = 1 << 20;
/// Most attachments of a message that are listed.
const ATTACHMENTS: usize = 100;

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
        for one in &mut attachments {
            // Such a sign can show `gpj.exe` as `exe.jpg`.
            let turns = |c: char| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
            one.name = line(&label(&one.name.replace(turns, "")));
            one.kind = line(&label(&one.kind));
        }
        Some(Text {
            body: shorten(body),
            html: (!html.is_empty()).then(|| shorten(html)),
            cut,
            attachments,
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
    let attachments = mail.attachments().map(|part| Attachment {
        name: part.attachment_name().unwrap_or("").to_owned(),
        kind: part.content_type().map_or_else(
            || "text/plain".to_owned(),
            |kind| format!("{}/{}", kind.ctype(), kind.subtype().unwrap_or("")),
        ),
        size: Some(part.decoded_len() as u64),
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
    })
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

    #[test]
    fn what_the_server_took_apart_is_treated_alike() {
        let parts = Parts {
            text: vec![("a\r\nb\0".into(), false), ("<p>c</p>".into(), true)],
            html: vec!["<p>\0</p>".into()],
            attachments: Vec::new(),
            cut: true,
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
