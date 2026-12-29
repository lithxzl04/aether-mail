//! Reads calendars as JSON, one in a line, and prints which dates each program finds in them.
//! `trial.py` makes them and compares. With the name of a program only that one is asked.
use aether_calendar::{
    Point, STEPS, Series, Zones,
    jiff::{Timestamp, tz::TimeZone},
    split,
};
use calcard_next::{common::timezone::Tz, icalendar::ICalendar};
use ical::{recur::instant::IcalRecurTimeline, tree::cst::IcalCst, tzdb};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

/// More dates than this are not compared.
const MOST: usize = 1000;
/// Then a program counts as hanging.
const PATIENCE: Duration = Duration::from_secs(3);

/// Start and end in seconds since 1970, and what the program says about it.
type Answer = (Vec<(i64, i64)>, String);

fn ours(text: &str, from: i64, until: i64) -> Answer {
    let home = TimeZone::UTC;
    let time = |at| Timestamp::from_second(at).unwrap();
    let Some(file) = split(text.as_bytes()) else {
        return (Vec::new(), "damaged".into());
    };
    let zones = Zones::new(&file.zones);
    let (mut all, mut notes) = (Vec::new(), String::new());
    if !file.large.is_empty() {
        notes += "too large ";
    }
    for raw in file.events.values() {
        let series = Series::read(raw, &zones);
        let (dates, whole) = series.dates(time(from), time(until), &home, &mut STEPS.clone());
        for (set, note) in [
            (!whole, "too long "),
            (series.unsure, "unsure "),
            (series.lost > 0, "lost "),
        ] {
            notes += if set { note } else { "" };
        }
        let second = |point: Point| point.moment(&home).as_second();
        all.extend(dates.iter().map(|one| (second(one.start), second(one.end))));
    }
    (all, notes)
}

fn calcard(text: &str, from: i64, until: i64) -> Answer {
    let calendar = match ICalendar::parse(text) {
        Ok(calendar) => calendar,
        Err(_) => return (Vec::new(), "damaged".into()),
    };
    let time = |at| Timestamp::from_second(at).unwrap();
    let found = calendar.expand_dates_between(Tz::UTC, time(from), time(until), MOST);
    let all = found.events.iter().map(|one| {
        let start = one.start.timestamp().as_second();
        let end = match &one.end {
            calcard_next::icalendar::dates::TimeOrDelta::Time(end) => end.timestamp().as_second(),
            calcard_next::icalendar::dates::TimeOrDelta::Delta(delta) => start + delta.as_secs(),
        };
        (start, end)
    });
    let notes = match found.errors.is_empty() {
        true => String::new(),
        false => "error".into(),
    };
    (all.collect(), notes)
}

fn icalrs(text: &str, from: i64, until: i64) -> Answer {
    let Ok(tree) = IcalCst::parse(text) else {
        return (Vec::new(), "damaged".into());
    };
    let calendar = tree.decode();
    let zones = tzdb::zones(&calendar.components, 2100);
    let line = IcalRecurTimeline::of_uid(&calendar.components, "1", &zones);
    let all = line.expand(from, until).take(MOST);
    (all.map(|one| (one.start, one.end)).collect(), String::new())
}

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut programs = vec![
        ("ours", ours as fn(&str, i64, i64) -> Answer),
        ("calcard", calcard),
        ("icalrs", icalrs),
    ];
    if let Some(only) = std::env::args().nth(1) {
        programs.retain(|(name, _)| *name == only);
    }
    std::panic::set_hook(Box::new(|_| {}));
    for line in io::stdin().lock().lines() {
        let case: Value = serde_json::from_str(&line?)?;
        let mut answer = json!({"id":case["id"]});
        for &(name, program) in &programs {
            let text = case["ics"].as_str().unwrap().to_owned();
            let [from, until] = ["from", "until"].map(|one| case[one].as_i64().unwrap());
            let (tell, told) = mpsc::channel();
            thread::spawn(move || {
                let start = Instant::now();
                let work = AssertUnwindSafe(|| program(&text, from, until));
                let _ = tell.send((catch_unwind(work), start.elapsed()));
            });
            answer[name] = match told.recv_timeout(PATIENCE) {
                Ok((Ok((mut dates, notes)), time)) => {
                    dates.sort_unstable();
                    json!({"dates":dates,"notes":notes.trim(),"time":time.as_micros() as u64})
                }
                Ok((Err(_), time)) => {
                    json!({"dates":[],"notes":"panic","time":time.as_micros() as u64})
                }
                // The thread goes on until the program ends.
                Err(_) => json!({"dates":[],"notes":"hangs","time":PATIENCE.as_micros() as u64}),
            };
        }
        writeln!(out, "{answer}")?;
    }
    Ok(())
}
