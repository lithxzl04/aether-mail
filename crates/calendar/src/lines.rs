//! The outer form of a calendar: lines, and what stands between BEGIN and END.
use crate::LARGEST;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

/// A calendar in its parts. The bytes of each are those of the file.
#[derive(Debug, Default, PartialEq)]
pub struct File {
    /// All of its time zones, one after the other.
    pub zones: Vec<u8>,
    /// By their UID. A series and its changed dates are one event.
    pub events: BTreeMap<String, Vec<u8>>,
    /// The UIDs of those that have a part which is too large.
    pub large: BTreeSet<String>,
}

/// A property such as `DTSTART;TZID=Europe/Berlin:20270101T090000`.
pub struct Property {
    /// In capitals, like the names of the parameters.
    pub name: String,
    pub parameters: Vec<(String, String)>,
    pub value: String,
}

impl Property {
    pub fn read(line: &[u8]) -> Option<Self> {
        let line = String::from_utf8_lossy(line);
        let mut quoted = false;
        let mut ends = line.char_indices().filter(|(_, c)| {
            quoted ^= *c == '"';
            !quoted && matches!(c, ';' | ':')
        });
        let (mut from, mut words) = (0, Vec::new());
        let value = loop {
            let (at, sign) = ends.next()?;
            words.push(&line[from..at]);
            from = at + 1;
            if sign == ':' {
                break line[from..].to_owned();
            }
        };
        let mut words = words.into_iter();
        let name = words.next()?.trim().to_ascii_uppercase();
        let parameters = words.filter_map(|word| word.split_once('='));
        let parameters = parameters.map(|(name, value)| {
            let value = value.trim().trim_matches('"');
            (name.trim().to_ascii_uppercase(), value.to_owned())
        });
        Some(Self {
            name,
            parameters: parameters.collect(),
            value,
        })
    }

    pub fn parameter(&self, name: &str) -> Option<&str> {
        let mut all = self.parameters.iter();
        all.find(|(one, _)| one == name).map(|(_, value)| &**value)
    }

    /// The value as somebody typed it.
    pub fn text(&self) -> String {
        let mut text = String::with_capacity(self.value.len());
        let mut signs = self.value.chars();
        while let Some(sign) = signs.next() {
            text.push(match sign {
                '\\' => match signs.next() {
                    Some('n' | 'N') => '\n',
                    Some(other) => other,
                    None => '\\',
                },
                sign => sign,
            });
        }
        text
    }
}

/// The lines that are not empty, with where they stand. A long line can be folded, even in the
/// middle of a letter, so this has to come before reading any text.
pub fn lines(raw: &[u8]) -> impl Iterator<Item = (Range<usize>, Cow<'_, [u8]>)> {
    let mut at = 0;
    let physical = move || {
        let rest = raw.get(at..).filter(|rest| !rest.is_empty())?;
        let length = rest.iter().position(|&byte| byte == b'\n');
        let range = at..at + length.map_or(rest.len(), |length| length + 1);
        at = range.end;
        Some(range)
    };
    let content = move |range: &Range<usize>| {
        let line = &raw[range.clone()];
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        line.strip_suffix(b"\r").unwrap_or(line)
    };
    let mut physical = std::iter::from_fn(physical).peekable();
    std::iter::from_fn(move || {
        loop {
            let mut range = physical.next()?;
            let mut line = Cow::Borrowed(content(&range));
            let folded = |next: &Range<usize>| matches!(raw[next.start], b' ' | b'\t');
            while let Some(more) = physical.next_if(folded) {
                line.to_mut().extend(content(&more).iter().skip(1));
                range.end = more.end;
            }
            if !line.is_empty() {
                return Some((range, line));
            }
        }
    })
}

/// The name behind BEGIN or END.
fn component(line: &[u8], word: &str) -> Option<String> {
    let start = line.get(..word.len())?;
    let name = start.eq_ignore_ascii_case(word.as_bytes());
    name.then(|| String::from_utf8_lossy(&line[word.len()..]))
        .map(|name| name.trim().to_ascii_uppercase())
}

/// Calls `each` with the properties of a component, and the names of all components around them.
/// `None` if one of them does not end.
pub fn walk(raw: &[u8], mut each: impl FnMut(&[String], Range<usize>, &[u8])) -> Option<()> {
    let mut open: Vec<String> = Vec::new();
    for (range, line) in lines(raw) {
        if let Some(name) = component(&line, "BEGIN:") {
            open.push(name);
        }
        each(&open, range, &line);
        if let Some(name) = component(&line, "END:")
            && open.pop()? != name
        {
            return None;
        }
    }
    open.is_empty().then_some(())
}

/// Takes a file apart. `None` if it is no calendar or if its end is missing, because then nobody
/// knows which events are missing with it.
pub fn split(file: &[u8]) -> Option<File> {
    let file = file.strip_prefix(b"\xef\xbb\xbf").unwrap_or(file);
    let mut found = File::default();
    let (mut start, mut uid) = (0, None);
    // For an event without an UID, which is not allowed but exists.
    let mut instead = String::new();
    let mut calendar = false;
    walk(file, |open, range, line| {
        let within = |names: &[&str]| open.iter().eq(names);
        let ends = |name| component(line, "END:").as_deref() == Some(name);
        calendar |= within(&["VCALENDAR"]);
        if (within(&["VCALENDAR", "VEVENT"]) || within(&["VCALENDAR", "VTIMEZONE"]))
            && component(line, "BEGIN:").is_some()
        {
            (start, uid) = (range.start, None);
            instead.clear();
        }
        if within(&["VCALENDAR", "VTIMEZONE"]) && ends("VTIMEZONE") {
            found.zones.extend(&file[start..range.end]);
        }
        if !within(&["VCALENDAR", "VEVENT"]) {
            return;
        }
        if ends("VEVENT") {
            let uid = uid.take().unwrap_or_else(|| instead.clone());
            let event = &file[start..range.end];
            if event.len() > LARGEST {
                found.large.insert(uid);
            } else {
                found.events.entry(uid).or_default().extend(event);
            }
            return;
        }
        match Property::read(line) {
            Some(one) if one.name == "UID" => uid = Some(one.value),
            Some(one) if matches!(&*one.name, "DTSTART" | "SUMMARY") => {
                instead.extend([&*one.name, ":", &*one.value, "\n"]);
            }
            _ => {}
        }
    })?;
    // Without one of its changed dates an event would show the old one.
    found.events.retain(|uid, _| !found.large.contains(uid));
    calendar.then_some(found)
}

/// Is the same for two versions of an event that differ in nothing but DTSTAMP. Some servers write
/// the time of the download there.
pub fn mark(event: &[u8]) -> u64 {
    let mut hash = DefaultHasher::new();
    for (_, line) in lines(event) {
        let name = line.split(|byte| matches!(byte, b';' | b':')).next();
        if !name.is_some_and(|name| name.eq_ignore_ascii_case(b"DTSTAMP")) {
            line.hash(&mut hash);
        }
    }
    hash.finish()
}
