//! How senders and times look.
use aether_ipc::{Attachment, State};
use gtk4::glib::{DateTime, format_size};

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

/// The time today, the day this year, or the full date. `received` is in seconds since 1970, and
/// 0 means unknown.
pub fn date(received: i64, now: &DateTime) -> String {
    let format = |time: &DateTime| {
        let same = |format| time.format(format).ok() == now.format(format).ok();
        time.format(match (same("%F"), same("%Y")) {
            (true, _) => "%H:%M",
            (_, true) => "%-d %b",
            _ => "%F",
        })
    };
    local(received, now, format)
}

/// Day and time in full.
pub fn moment(received: i64, now: &DateTime) -> String {
    local(received, now, |time| time.format("%a %-d %b %Y, %H:%M"))
}

/// In the time zone of `now`.
fn local<E>(
    received: i64,
    now: &DateTime,
    format: impl Fn(&DateTime) -> Result<gtk4::glib::GString, E>,
) -> String {
    let time = (received != 0).then(|| DateTime::from_unix_utc(received).ok());
    let time = time
        .flatten()
        .and_then(|t| t.to_timezone(&now.timezone()).ok());
    let text = time.and_then(|time| format(&time).ok());
    text.map(String::from).unwrap_or_default()
}

/// What the user has to know about the text below, or nothing.
pub fn about(state: State, text: &str) -> &'static str {
    match state {
        State::Waiting => "The text of this message is not here yet.",
        State::Unreadable => "The text of this message cannot be read.",
        State::Cut => "This message is cut off. Only its beginning is here.",
        State::Whole if text.trim().is_empty() => "This message has no text.",
        State::Whole => "",
    }
}

/// The attachments in one line, or nothing.
pub fn attachments(all: &[Attachment]) -> String {
    let each = all.iter().map(|Attachment { name, kind, size }| {
        let name = if name.is_empty() { kind } else { name };
        match size {
            Some(size) => format!("{name} ({})", format_size(*size)),
            None => format!("{name}, and maybe more"),
        }
    });
    match each.collect::<Vec<_>>().join(", ") {
        all if all.is_empty() => all,
        all => format!("Attached: {all}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachments_fit_in_a_line() {
        let one = |name: &str, size| Attachment {
            name: name.into(),
            kind: "image/png".into(),
            size,
        };
        assert_eq!(attachments(&[]), "");
        let line = attachments(&[one("a.png", Some(2_100_000)), one("", None)]);
        assert_eq!(
            line,
            "Attached: a.png (2.1\u{a0}MB), image/png, and maybe more"
        );
        assert_eq!(about(State::Whole, "a"), "");
        assert_ne!(about(State::Whole, " \n"), "");
    }
    use gtk4::glib::TimeZone;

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
    fn dates_are_as_short_as_possible() {
        let zone = TimeZone::from_offset(7 * 3600);
        let now = DateTime::new(&zone, 2026, 12, 23, 1, 0, 0.0).unwrap();
        let seconds = now.to_unix();
        assert_eq!(date(seconds - 1800, &now), "00:30");
        // Still the same day in UTC, but not here.
        assert_eq!(date(seconds - 2 * 3600, &now), "22 Dec");
        assert_eq!(date(seconds - 400 * 86_400, &now), "2025-11-18");
        assert_eq!(moment(seconds, &now), "Wed 23 Dec 2026, 01:00");
        for unknown in [0, i64::MIN, i64::MAX] {
            assert_eq!(date(unknown, &now), "");
        }
    }
}
