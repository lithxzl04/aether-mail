//! Reads mail with `mail-parser` (ADR-0022). Nothing else uses the library, so it can be replaced
//! here. `cargo audit` does not know its security notices, see the decision.
use super::{label, sender};
use mail_parser::MessageParser;
use std::panic::catch_unwind;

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

/// An encoded name can hold line breaks and other signs that have no place in a list.
fn line(text: &str) -> String {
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
}
