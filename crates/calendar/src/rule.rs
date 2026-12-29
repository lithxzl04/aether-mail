//! Repeating rules (RFC 5545 §3.3.10), on the clock of the place where the event is. What a time
//! zone makes of the result is not known here.
use crate::zone::moment;
use jiff::{
    SignedDuration,
    civil::{Date, DateTime, Time, Weekday},
};

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
enum Frequency {
    Secondly,
    Minutely,
    Hourly,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

/// The end of a rule, which still belongs to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Until {
    /// With all of this day.
    Day(Date),
    /// On the clock of the event.
    Local(DateTime),
    Utc(DateTime),
}

/// Empty lists allow everything.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    frequency: Frequency,
    interval: i64,
    pub count: Option<u32>,
    pub until: Option<Until>,
    seconds: Vec<i16>,
    minutes: Vec<i16>,
    hours: Vec<i16>,
    /// Which one in the month or year, or 0 for all of them.
    weekdays: Vec<(i16, Weekday)>,
    month_days: Vec<i16>,
    year_days: Vec<i16>,
    weeks: Vec<i16>,
    months: Vec<i16>,
    positions: Vec<i16>,
    week_start: Weekday,
}

/// Not all dates were found within the steps.
#[derive(Debug, PartialEq)]
pub struct TooLong;

fn spend(steps: &mut u32, some: usize) -> Result<(), TooLong> {
    let left = usize::try_from(*steps).map_err(|_| TooLong)?;
    *steps = left.checked_sub(some).ok_or(TooLong)? as u32;
    Ok(())
}

fn weekday(name: &str) -> Option<Weekday> {
    Some(match name {
        "MO" => Weekday::Monday,
        "TU" => Weekday::Tuesday,
        "WE" => Weekday::Wednesday,
        "TH" => Weekday::Thursday,
        "FR" => Weekday::Friday,
        "SA" => Weekday::Saturday,
        "SU" => Weekday::Sunday,
        _ => return None,
    })
}

/// Different numbers in order. With `least` below zero they can count from the end, and there is
/// no 0.
fn numbers(list: &str, least: i16, most: i16) -> Option<Vec<i16>> {
    let number = |text: &str| {
        let number = text.trim().parse().ok()?;
        let fits = (least..=most).contains(&number) && (least >= 0 || number != 0);
        fits.then_some(number)
    };
    let mut numbers: Vec<i16> = list.split(',').map(number).collect::<Option<_>>()?;
    numbers.sort_unstable();
    numbers.dedup();
    Some(numbers)
}

fn weekdays(list: &str) -> Option<Vec<(i16, Weekday)>> {
    let one = |text: &str| {
        let text = text.trim();
        let (number, name) = text.split_at_checked(text.len().checked_sub(2)?)?;
        let number = match number {
            "" => 0,
            number => *numbers(number, -53, 53)?.first()?,
        };
        Some((number, weekday(name)?))
    };
    let mut days: Vec<_> = list.split(',').map(one).collect::<Option<_>>()?;
    days.sort_unstable_by_key(|(number, day)| (*number, day.to_monday_zero_offset()));
    days.dedup();
    Some(days)
}

/// Whether a list has this place, counted from the start or from the end.
fn has(list: &[i16], place: i16, of: i16) -> bool {
    list.contains(&place) || list.contains(&(place - of - 1))
}

fn after(date: Date, days: i64) -> Option<Date> {
    let time = SignedDuration::try_from_hours(days.checked_mul(24)?)?;
    date.checked_add(time).ok()
}

const ORIGIN: DateTime = DateTime::constant(1970, 1, 1, 0, 0, 0, 0);

/// Seconds since 1970 on a clock without a zone.
fn seconds(at: DateTime) -> i64 {
    ORIGIN.duration_until(at).as_secs()
}

fn at(seconds: i64) -> Option<DateTime> {
    ORIGIN.checked_add(SignedDuration::from_secs(seconds)).ok()
}

/// How many times `length` fits, rounded up.
fn up(time: i64, length: i64) -> i64 {
    time.div_euclid(length) + i64::from(time.rem_euclid(length) > 0)
}

impl Rule {
    /// `None` if there is anything in it that Aether does not know, because it could mean other
    /// dates.
    pub fn read(text: &str) -> Option<Self> {
        let mut rule = Self {
            frequency: Frequency::Daily,
            interval: 1,
            count: None,
            until: None,
            seconds: Vec::new(),
            minutes: Vec::new(),
            hours: Vec::new(),
            weekdays: Vec::new(),
            month_days: Vec::new(),
            year_days: Vec::new(),
            weeks: Vec::new(),
            months: Vec::new(),
            positions: Vec::new(),
            week_start: Weekday::Monday,
        };
        let text = text.trim().to_ascii_uppercase();
        let positive = |value: &str| value.parse::<u32>().ok().filter(|n| *n > 0);
        let mut frequency = None;
        for part in text.split(';').filter(|part| !part.is_empty()) {
            let (name, value) = part.split_once('=')?;
            let value = value.trim();
            match name.trim() {
                "FREQ" => {
                    frequency = Some(match value {
                        "SECONDLY" => Frequency::Secondly,
                        "MINUTELY" => Frequency::Minutely,
                        "HOURLY" => Frequency::Hourly,
                        "DAILY" => Frequency::Daily,
                        "WEEKLY" => Frequency::Weekly,
                        "MONTHLY" => Frequency::Monthly,
                        "YEARLY" => Frequency::Yearly,
                        _ => return None,
                    });
                }
                "INTERVAL" => rule.interval = positive(value)?.into(),
                "COUNT" => rule.count = Some(positive(value)?),
                "UNTIL" => {
                    rule.until = Some(match moment(value)? {
                        (day, None) => Until::Day(day),
                        (day, Some((time, true))) => Until::Utc(day.to_datetime(time)),
                        (day, Some((time, false))) => Until::Local(day.to_datetime(time)),
                    });
                }
                "BYSECOND" => {
                    rule.seconds = numbers(value, 0, 60)?;
                    // Aether knows no leap seconds. The standard then wants the second before.
                    rule.seconds
                        .iter_mut()
                        .for_each(|one| *one = (*one).min(59));
                    rule.seconds.dedup();
                }
                "BYMINUTE" => rule.minutes = numbers(value, 0, 59)?,
                "BYHOUR" => rule.hours = numbers(value, 0, 23)?,
                "BYDAY" => rule.weekdays = weekdays(value)?,
                "BYMONTHDAY" => rule.month_days = numbers(value, -31, 31)?,
                "BYYEARDAY" => rule.year_days = numbers(value, -366, 366)?,
                "BYWEEKNO" => rule.weeks = numbers(value, -53, 53)?,
                "BYMONTH" => rule.months = numbers(value, 1, 12)?,
                "BYSETPOS" => rule.positions = numbers(value, -366, 366)?,
                "WKST" => rule.week_start = weekday(value)?,
                _ => return None,
            }
        }
        rule.frequency = frequency?;
        if rule.frequency < Frequency::Monthly {
            // A week has only one of each, so the number means nothing.
            rule.weekdays.iter_mut().for_each(|(number, _)| *number = 0);
        }
        Some(rule)
    }

    /// What the rule leaves open comes from the start of the event.
    fn complete(&self, start: DateTime) -> Self {
        use Frequency::{Daily, Hourly, Minutely, Monthly, Weekly, Yearly};
        let mut rule = self.clone();
        let open = rule.month_days.is_empty() && rule.year_days.is_empty();
        if open && rule.weekdays.is_empty() {
            match self.frequency {
                Weekly => rule.weekdays = vec![(0, start.weekday())],
                Yearly if !rule.weeks.is_empty() => rule.weekdays = vec![(0, start.weekday())],
                Monthly | Yearly => rule.month_days = vec![start.day().into()],
                _ => {}
            }
            if self.frequency == Yearly && rule.weeks.is_empty() && rule.months.is_empty() {
                rule.months = vec![start.month().into()];
            }
        }
        for (list, least, own) in [
            (&mut rule.hours, Daily, start.hour()),
            (&mut rule.minutes, Hourly, start.minute()),
            (&mut rule.seconds, Minutely, start.second()),
        ] {
            if list.is_empty() && self.frequency >= least {
                *list = vec![own.into()];
            }
        }
        rule
    }

    fn week(&self, day: Date) -> Option<Date> {
        after(day, -i64::from(day.weekday().since(self.week_start)))
    }

    /// The year and number of a week. It belongs to the year that has most of its days.
    fn week_number(&self, day: Date) -> Option<(i16, i16)> {
        let middle = after(self.week(day)?, 3)?;
        Some((middle.year(), (middle.day_of_year() - 1) / 7 + 1))
    }

    /// Whether the rule names this day.
    fn fits(&self, day: Date) -> bool {
        let of_month = i16::from(day.days_in_month());
        let in_month = !self.months.is_empty() || self.frequency == Frequency::Monthly;
        let (place, of) = match in_month {
            true => (day.day().into(), of_month),
            false => (day.day_of_year(), day.days_in_year()),
        };
        let weekday = |(number, one): &(i16, Weekday)| {
            *one == day.weekday()
                && match *number {
                    0 => true,
                    number @ 1.. => (place - 1) / 7 + 1 == number,
                    number => (of - place) / 7 + 1 == -number,
                }
        };
        let week = || {
            let (year, week) = self.week_number(day)?;
            // This day is always in the last one.
            let (_, last) = self.week_number(Date::new(year, 12, 28).ok()?)?;
            Some(has(&self.weeks, week, last))
        };
        (self.months.is_empty() || self.months.contains(&day.month().into()))
            && (self.month_days.is_empty() || has(&self.month_days, day.day().into(), of_month))
            && (self.year_days.is_empty()
                || has(&self.year_days, day.day_of_year(), day.days_in_year()))
            && (self.weekdays.is_empty() || self.weekdays.iter().any(weekday))
            && (self.weeks.is_empty() || week().unwrap_or(false))
    }

    /// Calls `each` with the dates of the rule in order, from `start` to `until`, as long as it
    /// returns true. Leaves out most of those before `from`. `start` itself is only among them if
    /// it fits the rule.
    pub fn walk(
        &self,
        start: DateTime,
        from: DateTime,
        until: DateTime,
        steps: &mut u32,
        mut each: impl FnMut(DateTime) -> bool,
    ) -> Result<(), TooLong> {
        let rule = self.complete(start);
        let mut each = |one: DateTime| one < start || (one <= until && each(one));
        let length = match rule.frequency {
            Frequency::Secondly => 1,
            Frequency::Minutely => 60,
            Frequency::Hourly => 3600,
            _ => return rule.walk_days(start, from, until, steps, &mut each),
        };
        rule.walk_times(length, start, from, until, steps, &mut each)
    }

    /// The first day of a period and how many it has. Number 0 is the one with the start. `None`
    /// after the last year there is.
    fn period(&self, start: Date, number: i64) -> Option<(Date, i64)> {
        let place = number.checked_mul(self.interval)?;
        let month = |months: i64| {
            let year = i16::try_from(months.div_euclid(12)).ok()?;
            Date::new(year, months.rem_euclid(12) as i8 + 1, 1).ok()
        };
        let year = i64::from(start.year()) * 12;
        Some(match self.frequency {
            Frequency::Yearly => {
                let first = month(place.checked_mul(12)?.checked_add(year)?)?;
                (first, first.days_in_year().into())
            }
            Frequency::Monthly => {
                let first = month(place.checked_add(year + i64::from(start.month()) - 1)?)?;
                (first, first.days_in_month().into())
            }
            Frequency::Weekly => (after(self.week(start)?, place.checked_mul(7)?)?, 7),
            _ => (after(start, place)?, 1),
        })
    }

    /// The number of the period with this day, or of the one before it.
    fn number(&self, start: Date, day: Date) -> i64 {
        let months = |date: Date| i64::from(date.year()) * 12 + i64::from(date.month());
        let days = start.duration_until(day).as_hours().div_euclid(24);
        let distance = match self.frequency {
            Frequency::Yearly => i64::from(day.year()) - i64::from(start.year()),
            Frequency::Monthly => months(day) - months(start),
            Frequency::Weekly => days.div_euclid(7),
            _ => days,
        };
        distance.div_euclid(self.interval).max(0)
    }

    fn walk_days(
        &self,
        start: DateTime,
        from: DateTime,
        until: DateTime,
        steps: &mut u32,
        each: &mut dyn FnMut(DateTime) -> bool,
    ) -> Result<(), TooLong> {
        let times = self.times(&self.hours, &self.minutes);
        for number in self.number(start.date(), from.date()).. {
            let Some((first, days)) = self.period(start.date(), number) else {
                break;
            };
            if first > until.date() {
                break;
            }
            let mut found = Vec::new();
            for day in (0..days).map_while(|day| after(first, day)) {
                spend(steps, 1)?;
                if self.fits(day) {
                    spend(steps, times.len())?;
                    found.extend(times.iter().map(|time| day.to_datetime(*time)));
                }
            }
            if !self.pick(found).into_iter().all(&mut *each) {
                break;
            }
        }
        Ok(())
    }

    /// At most as many as a day has seconds.
    fn times(&self, hours: &[i16], minutes: &[i16]) -> Vec<Time> {
        let mut times = Vec::new();
        for hour in hours {
            for minute in minutes {
                let time = |second: &i16| {
                    let [hour, minute, second] = [hour, minute, second].map(|one| *one as i8);
                    Time::constant(hour, minute, second, 0)
                };
                times.extend(self.seconds.iter().map(time));
            }
        }
        times
    }

    /// Those that BYSETPOS names.
    fn pick(&self, all: Vec<DateTime>) -> Vec<DateTime> {
        if self.positions.is_empty() {
            return all;
        }
        let place = |position: &i16| match *position {
            position @ 1.. => Some(position as usize - 1),
            position => all.len().checked_sub(position.unsigned_abs().into()),
        };
        let mut places: Vec<_> = self.positions.iter().filter_map(place).collect();
        places.sort_unstable();
        places.dedup();
        let picked = places.iter().filter_map(|at| all.get(*at).copied());
        picked.collect()
    }

    /// The same for a rule that repeats within a day. A period has `length` seconds.
    fn walk_times(
        &self,
        length: i64,
        start: DateTime,
        from: DateTime,
        until: DateTime,
        steps: &mut u32,
        each: &mut dyn FnMut(DateTime) -> bool,
    ) -> Result<(), TooLong> {
        let origin = seconds(start).div_euclid(length);
        // The first period that begins at this time or later.
        let reach = |time: i64| up(up(time, length) - origin, self.interval);
        let mut number = reach(seconds(from) - length).max(0);
        let mut known = None;
        loop {
            let period = number.checked_mul(self.interval);
            let period = period.and_then(|place| origin.checked_add(place)?.checked_mul(length));
            let Some((time, now)) = period.and_then(|time| Some((time, at(time)?))) else {
                return Ok(());
            };
            if now > until {
                return Ok(());
            }
            spend(steps, 1)?;
            let day = now.date();
            let fits = match known {
                Some((known, fits)) if known == day => fits,
                _ => self.fits(day),
            };
            known = Some((day, fits));
            let allows = |list: &[i16], one: i8| list.is_empty() || list.contains(&one.into());
            // Goes on with the next day, hour or minute if nothing in this one fits.
            let skipped = match length {
                _ if !fits => 86_400,
                _ if !allows(&self.hours, now.hour()) => 3600,
                1 | 60 if !allows(&self.minutes, now.minute()) => 60,
                1 if !allows(&self.seconds, now.second()) => 1,
                _ => 0,
            };
            if skipped > 0 {
                number = reach((time.div_euclid(skipped) + 1) * skipped);
                continue;
            }
            let hour = [now.hour().into()];
            let times = match length {
                1 => vec![now.time()],
                60 => self.times(&hour, &[now.minute().into()]),
                _ => self.times(&hour, &self.minutes),
            };
            spend(steps, times.len())?;
            let found = times.into_iter().map(|time| day.to_datetime(time));
            if !self.pick(found.collect()).into_iter().all(&mut *each) {
                return Ok(());
            }
            number += 1;
        }
    }
}
