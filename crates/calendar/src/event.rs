//! An event with all of its dates.
use crate::{
    DATES,
    lines::{Property, walk},
    rule::{Rule, TooLong, Until},
    zone::{Zone, Zones, moment},
};
use jiff::{
    SignedDuration, Timestamp,
    civil::{Date, DateTime, Time},
    tz::TimeZone,
};
use std::collections::{BTreeMap, BTreeSet};

/// When something begins or ends. A whole day has no time and no zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Point {
    Day(Date),
    Time(Timestamp),
}

impl Point {
    /// The moment, or the first one of the day where the user is.
    pub fn moment(self, home: &TimeZone) -> Timestamp {
        match self {
            Self::Time(time) => time,
            Self::Day(day) => {
                let start = day.to_datetime(Time::midnight());
                let start = home.to_ambiguous_timestamp(start).compatible();
                start.unwrap_or(match day.year() > 0 {
                    true => Timestamp::MAX,
                    false => Timestamp::MIN,
                })
            }
        }
    }
}

/// The same as the calendar has it.
#[derive(Clone)]
enum Stamp {
    Day(Date),
    Time(DateTime, Zone),
}

impl Stamp {
    fn day(&self) -> Date {
        match self {
            Self::Day(day) => *day,
            Self::Time(at, _) => at.date(),
        }
    }

    fn at(&self) -> DateTime {
        match self {
            Self::Day(day) => day.to_datetime(Time::midnight()),
            Self::Time(at, _) => *at,
        }
    }

    /// The same kind at another time. `None` if that is beyond all years.
    fn point(&self, at: DateTime, home: &TimeZone) -> Option<Point> {
        Some(match self {
            Self::Day(_) => Point::Day(at.date()),
            Self::Time(_, zone) => Point::Time(zone.time(at, home)?),
        })
    }
}

#[derive(Clone, Default)]
enum Length {
    #[default]
    Open,
    Until(Stamp),
    For {
        days: i64,
        seconds: i64,
    },
}

/// What a length means for every date of an event.
#[derive(Clone, Copy)]
struct Span {
    /// On the clock, so that a day can have 23 hours.
    days: i64,
    seconds: i64,
}

impl Length {
    /// Reads `P1W`, `P1DT2H` and the like. One that goes back in time is none.
    fn read(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_uppercase();
        let back = text.starts_with('-');
        let rest = text.trim_start_matches(['+', '-']).strip_prefix('P')?;
        let (mut days, mut seconds, mut number) = (0, 0, String::new());
        let mut clock = false;
        for sign in rest.chars() {
            if sign.is_ascii_digit() {
                number.push(sign);
                continue;
            }
            if sign == 'T' && number.is_empty() {
                clock = true;
                continue;
            }
            let count = i64::from(number.parse::<u32>().ok()?);
            number.clear();
            match (sign, clock) {
                ('W', false) => days += count * 7,
                ('D', false) => days += count,
                ('H', true) => seconds += count * 3600,
                ('M', true) => seconds += count * 60,
                ('S', true) => seconds += count,
                _ => return None,
            }
        }
        if !number.is_empty() {
            return None;
        }
        Some(match back {
            true => Self::Open,
            false => Self::For { days, seconds },
        })
    }

    fn span(&self, start: &Stamp, home: &TimeZone) -> Span {
        let whole = matches!(start, Stamp::Day(_));
        let (days, seconds) = match self {
            Self::Open => (0, 0),
            Self::For { days, seconds } => (*days, *seconds),
            Self::Until(end) if whole => {
                let days = start.day().duration_until(end.day()).as_hours() / 24;
                (days, 0)
            }
            Self::Until(end) => {
                let end = match end {
                    Stamp::Day(_) => start.point(end.at(), home),
                    end => end.point(end.at(), home),
                };
                let start = start.point(start.at(), home);
                let seconds = start.zip(end).map(|(start, end)| {
                    let (start, end) = (start.moment(home), end.moment(home));
                    start.duration_until(end).as_secs()
                });
                (0, seconds.unwrap_or(0))
            }
        };
        match whole {
            true => Span {
                days: days.max(1),
                seconds: 0,
            },
            false => Span {
                days: days.max(0),
                seconds: seconds.max(0),
            },
        }
    }
}

impl Span {
    fn days(self) -> SignedDuration {
        SignedDuration::try_from_hours(self.days.saturating_mul(24)).unwrap_or(SignedDuration::MAX)
    }

    fn whole(self) -> SignedDuration {
        self.days()
            .saturating_add(SignedDuration::from_secs(self.seconds))
    }

    /// The end of a date that begins at `at`, or the end of time.
    fn end(self, kind: &Stamp, at: DateTime, home: &TimeZone) -> Point {
        let end = at.saturating_add(self.days());
        match kind.point(end, home) {
            Some(Point::Time(end)) => {
                let seconds = SignedDuration::from_secs(self.seconds);
                Point::Time(end.checked_add(seconds).unwrap_or(Timestamp::MAX))
            }
            Some(day) => day,
            None => Point::Time(Timestamp::MAX),
        }
    }
}

/// An event, or one changed date of a series.
#[derive(Default)]
pub struct Part {
    pub title: String,
    pub place: String,
    pub text: String,
    cancelled: bool,
    start: Option<Stamp>,
    length: Length,
    rules: Vec<Rule>,
    more: Vec<(Stamp, Option<Length>)>,
    except: Vec<Stamp>,
    /// The date of the series that this one replaces.
    instead: Option<Stamp>,
}

/// One date of an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Found {
    pub start: Point,
    /// The first moment or day that does not belong to it.
    pub end: Point,
    /// Its place in [`Series::parts`].
    pub part: usize,
}

/// An event with its changed dates.
#[derive(Default)]
pub struct Series {
    pub parts: Vec<Part>,
    /// Aether cannot read all of it, so its times or dates may be wrong.
    pub unsure: bool,
    /// How many of its parts have no date that Aether can read.
    pub lost: usize,
}

/// Dates that a series leaves out.
#[derive(Default)]
struct Except {
    times: BTreeSet<Point>,
    /// Whole days.
    days: BTreeSet<Date>,
    /// The days of `times`, for events of whole days.
    of_times: BTreeSet<Date>,
}

impl Except {
    fn add(&mut self, stamp: &Stamp, home: &TimeZone) {
        match stamp {
            Stamp::Day(day) => {
                self.days.insert(*day);
            }
            Stamp::Time(at, _) => {
                self.times.extend(stamp.point(*at, home));
                self.of_times.insert(at.date());
            }
        }
    }

    fn has(&self, at: DateTime, point: Point) -> bool {
        self.days.contains(&at.date())
            || match point {
                Point::Day(day) => self.of_times.contains(&day),
                time => self.times.contains(&time),
            }
    }
}

/// Reads values such as `20270131T093000`, and sets `unsure` if nobody knows the zone.
struct Reader<'a> {
    zones: &'a Zones,
    unsure: bool,
}

impl Reader<'_> {
    fn stamp(&mut self, property: &Property, value: &str) -> Option<Stamp> {
        let (day, time) = moment(value)?;
        let Some((time, utc)) = time else {
            return Some(Stamp::Day(day));
        };
        let zone = match property.parameter("TZID") {
            _ if utc => Zone::System(TimeZone::UTC),
            None => Zone::Home,
            Some(name) => self.zones.get(name).unwrap_or_else(|| {
                self.unsure = true;
                Zone::Home
            }),
        };
        Some(Stamp::Time(day.to_datetime(time), zone))
    }

    fn stamps(&mut self, property: &Property) -> Vec<(Stamp, Option<Length>)> {
        let mut found = Vec::new();
        for value in property.value.split(',').filter(|v| !v.trim().is_empty()) {
            let (start, end) = match value.split_once('/') {
                Some((start, end)) => (start, Some(end)),
                None => (value, None),
            };
            let length = end.map(|end| match end.trim().starts_with(['P', 'p', '+', '-']) {
                true => Length::read(end),
                false => self.stamp(property, end).map(Length::Until),
            });
            match (self.stamp(property, start), length) {
                (Some(start), None) => found.push((start, None)),
                (Some(start), Some(Some(length))) => found.push((start, Some(length))),
                _ => self.unsure = true,
            }
        }
        found
    }

    fn property(&mut self, part: &mut Part, one: &Property) {
        match &*one.name {
            "SUMMARY" => part.title = one.text(),
            "LOCATION" => part.place = one.text(),
            "DESCRIPTION" => part.text = one.text(),
            "STATUS" => part.cancelled = one.value.trim().eq_ignore_ascii_case("CANCELLED"),
            "DTSTART" => part.start = self.stamp(one, &one.value),
            "DTEND" => match self.stamp(one, &one.value) {
                Some(end) => part.length = Length::Until(end),
                None => self.unsure = true,
            },
            "DURATION" => match Length::read(&one.value) {
                Some(length) => part.length = length,
                None => self.unsure = true,
            },
            "RRULE" => match Rule::read(&one.value) {
                Some(rule) => part.rules.push(rule),
                None => self.unsure = true,
            },
            "RDATE" => part.more.extend(self.stamps(one)),
            "EXDATE" => {
                let dates = self.stamps(one);
                part.except.extend(dates.into_iter().map(|(date, _)| date));
            }
            "RECURRENCE-ID" => {
                part.instead = self.stamp(one, &one.value);
                // Then it also changes all later dates, and Aether does not know how.
                self.unsure |= part.instead.is_none() || one.parameter("RANGE").is_some();
            }
            // Not in the standard any more.
            "EXRULE" => self.unsure = true,
            _ => {}
        }
    }
}

/// Which dates are looked for, and what was found.
struct Search<'a> {
    from: Timestamp,
    until: Timestamp,
    home: &'a TimeZone,
    found: BTreeMap<Point, Found>,
    /// There are more dates than anyone wants to see.
    full: bool,
}

impl Search<'_> {
    /// Returns whether to go on.
    fn add(&mut self, kind: &Stamp, at: DateTime, start: Point, span: Span, part: usize) -> bool {
        let end = span.end(kind, at, self.home);
        let (begins, ends) = (start.moment(self.home), end.moment(self.home));
        if begins < self.until && (ends > self.from || begins >= self.from) {
            if self.found.len() == DATES && !self.found.contains_key(&start) {
                self.full = true;
                return false;
            }
            self.found.insert(start, Found { start, end, part });
        }
        true
    }
}

impl Part {
    /// The dates of a series, without those in `except`.
    fn dates(
        &self,
        number: usize,
        search: &mut Search,
        except: &[&Except],
        steps: &mut u32,
    ) -> Result<(), TooLong> {
        let Some(start) = &self.start else {
            return Ok(());
        };
        let home = search.home;
        let span = self.length.span(start, home);
        // Everywhere on earth it is one of these days.
        let slack = SignedDuration::from_hours(48);
        let clock = |time| TimeZone::UTC.to_datetime(time);
        let from = clock(search.from);
        let from = from.saturating_sub(span.whole()).saturating_sub(slack);
        let until = clock(search.until).saturating_add(slack);
        let mut add = |kind: &Stamp, at: DateTime, span: Span| {
            let point = kind.point(at, home);
            point.is_none_or(|point| {
                except.iter().any(|one| one.has(at, point))
                    || search.add(kind, at, point, span, number)
            })
        };
        add(start, start.at(), span);
        for (more, length) in &self.more {
            let span = match length {
                Some(length) => length.span(more, home),
                None => span,
            };
            add(more, more.at(), span);
        }
        let utc = |at: DateTime| Point::Time(TimeZone::UTC.to_timestamp(at).unwrap_or_default());
        for rule in &self.rules {
            // The start of an event is always its first date.
            let mut left = rule.count.map(|count| count - 1);
            if left == Some(0) {
                continue;
            }
            let from = if left.is_some() { start.at() } else { from };
            rule.walk(start.at(), from, until, steps, |at| {
                if at == start.at() {
                    return true;
                }
                if left == Some(0) {
                    return false;
                }
                left = left.map(|left| left - 1);
                let point = start.point(at, home);
                let still = match (rule.until, start) {
                    (None, _) => true,
                    (Some(Until::Day(day)), _) => at.date() <= day,
                    (Some(Until::Local(until)), Stamp::Time(..)) => at <= until,
                    (Some(Until::Local(until)), Stamp::Day(_)) => at.date() <= until.date(),
                    // Not allowed for whole days. Then rather one day too many than one too few.
                    (Some(Until::Utc(until)), Stamp::Day(_)) if at.date() <= until.date() => true,
                    (Some(Until::Utc(until)), _) => {
                        point.is_none_or(|point| Point::Time(point.moment(home)) <= utc(until))
                    }
                };
                still && add(start, at, span)
            })?;
        }
        Ok(())
    }
}

impl Series {
    /// `raw` is an event of a [`File`](crate::File).
    pub fn read(raw: &[u8], zones: &Zones) -> Self {
        let mut series = Self::default();
        let mut reader = Reader {
            zones,
            unsure: false,
        };
        let mut part = Part::default();
        let whole = walk(raw, |open, _, line| {
            // Not the properties of an alarm.
            if !matches!(open, [event] if event == "VEVENT") {
                return;
            }
            let Some(one) = Property::read(line) else {
                return;
            };
            match &*one.name {
                "BEGIN" => part = Part::default(),
                "END" if part.start.is_some() => series.parts.push(std::mem::take(&mut part)),
                "END" => series.lost += 1,
                _ => reader.property(&mut part, &one),
            }
        });
        series.unsure = reader.unsure || whole.is_none();
        series
    }

    /// The dates that overlap this time, and whether these are all. `home` is the zone of the
    /// user, for whole days and times without a zone.
    pub fn dates(
        &self,
        from: Timestamp,
        until: Timestamp,
        home: &TimeZone,
        steps: &mut u32,
    ) -> (Vec<Found>, bool) {
        let mut replaced = Except::default();
        for instead in self.parts.iter().filter_map(|part| part.instead.as_ref()) {
            replaced.add(instead, home);
        }
        let (mut all, mut complete) = (Vec::new(), true);
        for (number, part) in self.parts.iter().enumerate() {
            if part.cancelled {
                continue;
            }
            let mut search = Search {
                from,
                until,
                home,
                found: BTreeMap::new(),
                full: false,
            };
            if let (Some(start), Some(_)) = (&part.start, &part.instead) {
                let span = part.length.span(start, home);
                if let Some(point) = start.point(start.at(), home) {
                    search.add(start, start.at(), point, span, number);
                }
            } else {
                let mut own = Except::default();
                part.except.iter().for_each(|one| own.add(one, home));
                let done = part.dates(number, &mut search, &[&own, &replaced], steps);
                complete &= done.is_ok() && !search.full;
            }
            all.extend(search.found.into_values());
        }
        all.sort_unstable_by_key(|one| (one.start.moment(home), *one));
        (all, complete)
    }

    /// A moment after which the event has no date any more, wherever the user is. `None` if it
    /// never ends, or if that is not sure.
    pub fn end(&self, steps: &mut u32) -> Option<Timestamp> {
        let mut rules = self.parts.iter().flat_map(|part| &part.rules);
        // What is lost now, a later Aether may be able to read.
        let sure = !self.unsure && self.lost == 0;
        if !sure || rules.any(|rule| rule.count.is_none() && rule.until.is_none()) {
            return None;
        }
        let utc = TimeZone::UTC;
        let (all, complete) = self.dates(Timestamp::MIN, Timestamp::MAX, &utc, steps);
        let last = all.iter().map(|one| one.end.moment(&utc)).max();
        let last = last.unwrap_or(Timestamp::MIN);
        // A country can also change its zone later on.
        let last = last.checked_add(SignedDuration::from_hours(48));
        complete.then(|| last.unwrap_or(Timestamp::MAX))
    }
}
