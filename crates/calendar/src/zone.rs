//! What time it is where an event takes place. The rules of this system come first, because
//! countries change theirs and a calendar keeps the old ones. The calendar's own count only for a
//! zone that this system does not know, such as the names that Outlook uses.
use crate::{
    lines::{Property, walk},
    rule::{Rule, Until},
};
use jiff::{
    SignedDuration, Timestamp,
    civil::{Date, DateTime, Time},
    tz::TimeZone,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::Arc,
};

/// For all zones of a calendar together. One with two rules takes about 100,000.
const STEPS: u32 = 5_000_000;
/// The years for which the changes of a zone are calculated.
/// shortcut: later on, the last one goes on for ever. Calculate more when 2100 comes near.
const YEARS: [DateTime; 2] = [
    DateTime::constant(1970, 1, 1, 0, 0, 0, 0),
    DateTime::constant(2100, 1, 1, 0, 0, 0, 0),
];

/// Reads `20270131` or `20270131T093000`, and whether a `Z` for UTC follows.
pub fn moment(text: &str) -> Option<(Date, Option<(Time, bool)>)> {
    let digits = |text: &str| {
        let all = text.bytes().all(|byte| byte.is_ascii_digit());
        text.parse::<i16>().ok().filter(|_| all)
    };
    let text = text.trim();
    let (date, time) = match text.split_once(['T', 't']) {
        Some((date, time)) => (date, Some(time)),
        None => (text, None),
    };
    let part = |text: &str, from: usize, to: usize| {
        let number = text.get(from..to).and_then(digits)?;
        i8::try_from(number).ok()
    };
    if date.len() != 8 {
        return None;
    }
    let year = date.get(..4).and_then(digits)?;
    let date = Date::new(year, part(date, 4, 6)?, part(date, 6, 8)?).ok()?;
    let Some(time) = time else {
        return Some((date, None));
    };
    let clock = time.strip_suffix(['Z', 'z']);
    let (clock, utc) = (clock.unwrap_or(time), clock.is_some());
    if clock.len() != 6 {
        return None;
    }
    // There are no leap seconds here either.
    let second = part(clock, 4, 6).filter(|second| *second <= 60)?.min(59);
    let time = Time::new(part(clock, 0, 2)?, part(clock, 2, 4)?, second, 0).ok()?;
    Some((date, Some((time, utc))))
}

#[derive(Clone)]
pub enum Zone {
    /// Wherever the user is.
    Home,
    System(TimeZone),
    Own(Arc<Own>),
}

impl Zone {
    /// A time that a change of the clocks leaves out counts as if they had not changed yet, and one
    /// that comes twice is the first of the two (RFC 5545 §3.3.5).
    pub fn time(&self, at: DateTime, home: &TimeZone) -> Option<Timestamp> {
        let zone = match self {
            Self::Home => home,
            Self::System(zone) => zone,
            Self::Own(own) => return own.time(at),
        };
        zone.to_ambiguous_timestamp(at).compatible().ok()
    }
}

/// A zone as a calendar describes it.
pub struct Own {
    /// Seconds from UTC before the first change.
    before: i64,
    /// From when on the clock shows which time, in order.
    changes: Vec<(DateTime, i64)>,
}

/// One of the two times of a zone, and when it begins.
#[derive(Default)]
struct Half {
    start: Option<DateTime>,
    from: Option<i64>,
    to: Option<i64>,
    rules: Vec<Option<Rule>>,
    more: Vec<Option<DateTime>>,
}

fn utc(at: DateTime, offset: i64) -> Option<Timestamp> {
    let time = at.checked_sub(SignedDuration::from_secs(offset)).ok()?;
    TimeZone::UTC.to_timestamp(time).ok()
}

/// Reads `+0100` or `-003020` as seconds.
fn offset(text: &str) -> Option<i64> {
    let text = text.trim();
    let (sign, digits) = match text.split_at_checked(1)? {
        ("+", digits) => (1, digits),
        ("-", digits) => (-1, digits),
        _ => return None,
    };
    let part = |at: usize| digits.get(at..at + 2)?.parse::<u8>().ok().map(i64::from);
    let seconds = match digits.len() {
        4 => 0,
        6 => part(4)?,
        _ => return None,
    };
    let time = part(0)? * 3600 + part(2)? * 60 + seconds;
    (time < 86_400).then_some(sign * time)
}

impl Half {
    fn begins(&self, steps: &mut u32, changes: &mut Vec<(DateTime, i64)>) -> Option<()> {
        let (start, from, to) = (self.start?, self.from?, self.to?);
        // The hour that is left out still counts as the time before it.
        let gap = SignedDuration::from_secs((to - from).max(0));
        let mut found = vec![start];
        found.extend(self.more.iter().copied().collect::<Option<Vec<_>>>()?);
        for rule in &self.rules {
            let rule = rule.as_ref()?;
            let mut left = rule.count;
            // With a number of dates, all of them have to be counted.
            let first = if left.is_some() { start } else { YEARS[0] };
            let walked = rule.walk(start, first, YEARS[1], steps, |at| {
                let still = match rule.until {
                    None => true,
                    Some(Until::Day(day)) => at.date() <= day,
                    Some(Until::Local(until)) => at <= until,
                    Some(Until::Utc(until)) => utc(at, from) <= utc(until, 0),
                } && left != Some(0);
                left = left.map(|left| left.saturating_sub(1));
                if still {
                    found.push(at);
                }
                still
            });
            walked.ok()?;
        }
        let found = found.into_iter();
        changes.extend(found.filter_map(|at| Some((at.checked_add(gap).ok()?, to))));
        Some(())
    }
}

impl Own {
    fn read(raw: &[u8], steps: &mut u32) -> Option<Self> {
        let mut halves: Vec<Half> = Vec::new();
        walk(raw, |open, _, line| {
            let [_, half] = open else { return };
            if !matches!(&**half, "STANDARD" | "DAYLIGHT") {
                return;
            }
            let Some(one) = Property::read(line) else {
                return;
            };
            let at = |text: &str| {
                let (day, time) = moment(text)?;
                Some(day.to_datetime(time?.0))
            };
            if one.name == "BEGIN" {
                return halves.push(Half::default());
            }
            let Some(half) = halves.last_mut() else {
                return;
            };
            match &*one.name {
                "DTSTART" => half.start = at(&one.value),
                "TZOFFSETFROM" => half.from = offset(&one.value),
                "TZOFFSETTO" => half.to = offset(&one.value),
                "RRULE" => half.rules.push(Rule::read(&one.value)),
                "RDATE" => half.more.extend(one.value.split(',').map(at)),
                _ => {}
            }
        })?;
        let first = halves.iter().min_by_key(|half| half.start)?;
        let before = first.from?;
        let mut changes = Vec::new();
        for half in &halves {
            half.begins(steps, &mut changes)?;
        }
        changes.sort_unstable();
        Some(Self { before, changes })
    }

    fn time(&self, at: DateTime) -> Option<Timestamp> {
        let passed = self.changes.partition_point(|(from, _)| *from <= at);
        let last = passed.checked_sub(1).map(|last| self.changes[last].1);
        utc(at, last.unwrap_or(self.before))
    }
}

/// The zones that the events of a calendar name.
pub struct Zones {
    system: fn(&str) -> Option<TimeZone>,
    /// Their descriptions in the calendar, by name.
    described: HashMap<String, Vec<u8>>,
    known: RefCell<HashMap<String, Option<Zone>>>,
    steps: Cell<u32>,
}

impl Zones {
    /// `raw` is [`File::zones`](crate::File::zones).
    pub fn new(raw: &[u8]) -> Self {
        Self::with(raw, |name| TimeZone::get(name).ok())
    }

    pub(crate) fn with(raw: &[u8], system: fn(&str) -> Option<TimeZone>) -> Self {
        let mut described = HashMap::new();
        let (mut start, mut name) = (0, None);
        // What comes after damage is not known then.
        let _ = walk(raw, |open, range, line| {
            let one = match open {
                [zone] if zone == "VTIMEZONE" => Property::read(line),
                _ => None,
            };
            let Some(one) = one else { return };
            match &*one.name {
                "BEGIN" => (start, name) = (range.start, None),
                "TZID" => name = Some(one.value),
                "END" => {
                    let name = name.take().unwrap_or_default();
                    described.insert(name, raw[start..range.end].to_vec());
                }
                _ => {}
            }
        });
        Self {
            system,
            described,
            known: RefCell::default(),
            steps: Cell::new(STEPS),
        }
    }

    /// `None` if nobody knows it.
    pub(crate) fn get(&self, name: &str) -> Option<Zone> {
        if let Some(known) = self.known.borrow().get(name) {
            return known.clone();
        }
        let own = || {
            let mut steps = self.steps.get();
            let own = Own::read(self.described.get(name)?, &mut steps);
            self.steps.set(steps);
            own.map(|own| Zone::Own(Arc::new(own)))
        };
        let zone = (self.system)(name).map(Zone::System).or_else(own);
        self.known.borrow_mut().insert(name.into(), zone.clone());
        zone
    }
}
