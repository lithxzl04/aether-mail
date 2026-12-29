//! How senders and times look.
use aether_ipc::{Attachment, State};
use gtk4::glib::{DateTime, format_size};

/// Keep the same monogram in the list and reader, even when uppercasing expands a letter.
pub fn initials(sender: &str) -> String {
    sender
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .take(2)
        .collect()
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

/// A calendar day in the local time zone, including across daylight saving changes.
pub fn day(received: i64, now: &DateTime) -> String {
    local(received, now, |time| {
        let today = now.ymd();
        if time.ymd() == today {
            return Ok("Today".into());
        }
        if now.add_days(-1).is_ok_and(|y| time.ymd() == y.ymd()) {
            return Ok("Yesterday".into());
        }
        time.format(if time.year() == now.year() {
            "%a, %-d %b"
        } else {
            "%-d %b %Y"
        })
    })
}

/// Day and time in full.
pub fn moment(received: i64, now: &DateTime) -> String {
    local(received, now, |time| time.format("%a %-d %b %Y, %H:%M"))
}

/// The day of a date in the list of the coming ones. What began earlier goes on today.
pub fn coming(start: i64, now: &DateTime) -> String {
    local(start, now, |time| {
        if time.ymd() <= now.ymd() {
            return Ok("Today".into());
        }
        if now.add_days(1).is_ok_and(|next| time.ymd() == next.ymd()) {
            return Ok("Tomorrow".into());
        }
        time.format(DAY)
    })
}

const DAY: &str = "%a, %-d %b";
const TIME: &str = "%H:%M";

/// When a date is, beside the name of its day. Its end does not belong to it.
pub fn slot(start: i64, end: i64, whole: bool, now: &DateTime) -> String {
    let write = |at, format: &str| local(at, now, |time| time.format(format));
    // Sorts like the days themselves.
    let day = |at| write(at, "%F");
    let goes_on = day(start) < day(now.to_unix());
    let first = if goes_on { now.to_unix() } else { start };
    let longer = day((end - 1).max(start)) > day(first);
    match (whole, goes_on) {
        (true, _) if longer => format!("until {}", write(end - 1, DAY)),
        (true, _) => "all day".into(),
        (false, goes_on) => {
            let end = match longer {
                true => format!("{}, {}", write(end, DAY), write(end, TIME)),
                false => write(end, TIME),
            };
            let start = write(start, TIME);
            match goes_on {
                true => format!("until {end}"),
                false if start == end => start,
                false => format!("{start} – {end}"),
            }
        }
    }
}

/// The same in full.
pub fn span(start: i64, end: i64, whole: bool, now: &DateTime) -> String {
    let write = |at, format: &str| local(at, now, |time| time.format(format));
    let (day, last) = (write(start, FULL), write((end - 1).max(start), FULL));
    let (from, until) = (write(start, TIME), write(end, TIME));
    match (whole, day == last) {
        (true, true) => day,
        (true, false) => format!("{day} – {last}"),
        (false, _) if start == end => format!("{day}, {from}"),
        (false, true) => format!("{day}, {from} – {until}"),
        (false, false) => format!("{day}, {from} – {}, {until}", write(end, FULL)),
    }
}

const FULL: &str = "%a %-d %b %Y";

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
    fn initials_fit_two_characters() {
        assert_eq!(initials("  юрий  Weiß Jr"), "ЮW");
        assert_eq!(initials("山田 花子"), "山花");
        assert_eq!(initials("ß abc"), "SS");
        assert_eq!(initials("alice@example.test"), "A");
        assert_eq!(initials(""), "");
    }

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
    fn a_date_says_when_it_is() {
        let zone = TimeZone::from_offset(3600);
        let at = |day, hour, minute| {
            let month = if day < 20 { 1 } else { 12 };
            let year = if day < 20 { 2027 } else { 2026 };
            DateTime::new(&zone, year, month, day, hour, minute, 0.0).unwrap()
        };
        let now = at(30, 15, 0);
        let unix = |day, hour, minute| at(day, hour, minute).to_unix();
        for (start, end, whole, day, short, long) in [
            (
                unix(30, 9, 0),
                unix(30, 10, 30),
                false,
                "Today",
                "09:00 – 10:30",
                "Wed 30 Dec 2026, 09:00 – 10:30",
            ),
            (
                unix(31, 9, 0),
                unix(31, 9, 0),
                false,
                "Tomorrow",
                "09:00",
                "Thu 31 Dec 2026, 09:00",
            ),
            (
                unix(31, 22, 0),
                unix(1, 0, 0),
                false,
                "Tomorrow",
                "22:00 – 00:00",
                "Thu 31 Dec 2026, 22:00 – 00:00",
            ),
            (
                unix(1, 22, 0),
                unix(2, 6, 0),
                false,
                "Fri, 1 Jan",
                "22:00 – Sat, 2 Jan, 06:00",
                "Fri 1 Jan 2027, 22:00 – Sat 2 Jan 2027, 06:00",
            ),
            (
                unix(28, 22, 0),
                unix(30, 18, 0),
                false,
                "Today",
                "until 18:00",
                "Mon 28 Dec 2026, 22:00 – Wed 30 Dec 2026, 18:00",
            ),
            (
                unix(28, 22, 0),
                unix(31, 18, 0),
                false,
                "Today",
                "until Thu, 31 Dec, 18:00",
                "Mon 28 Dec 2026, 22:00 – Thu 31 Dec 2026, 18:00",
            ),
            (
                unix(2, 0, 0),
                unix(3, 0, 0),
                true,
                "Sat, 2 Jan",
                "all day",
                "Sat 2 Jan 2027",
            ),
            (
                unix(28, 0, 0),
                unix(31, 0, 0),
                true,
                "Today",
                "all day",
                "Mon 28 Dec 2026 – Wed 30 Dec 2026",
            ),
            (
                unix(28, 0, 0),
                unix(4, 0, 0),
                true,
                "Today",
                "until Sun, 3 Jan",
                "Mon 28 Dec 2026 – Sun 3 Jan 2027",
            ),
        ] {
            assert_eq!(coming(start, &now), day);
            assert_eq!(slot(start, end, whole, &now), short);
            assert_eq!(span(start, end, whole, &now), long);
        }
    }

    #[test]
    fn dates_are_as_short_as_possible() {
        let zone = TimeZone::from_offset(7 * 3600);
        let now = DateTime::new(&zone, 2026, 12, 23, 1, 0, 0.0).unwrap();
        let seconds = now.to_unix();
        assert_eq!(date(seconds - 1800, &now), "00:30");
        assert_eq!(day(seconds - 1800, &now), "Today");
        assert_eq!(day(seconds - 7200, &now), "Yesterday");
        assert_eq!(day(0, &now), "");
        // Still the same day in UTC, but not here.
        assert_eq!(date(seconds - 2 * 3600, &now), "22 Dec");
        assert_eq!(date(seconds - 400 * 86_400, &now), "2025-11-18");
        assert_eq!(moment(seconds, &now), "Wed 23 Dec 2026, 01:00");
        for unknown in [0, i64::MIN, i64::MAX] {
            assert_eq!(date(unknown, &now), "");
        }
    }
}
