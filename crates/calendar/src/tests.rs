//! Invented calendars. The thousands of rules that were compared with another program are in
//! `experiments/calendar`.
use super::*;
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use std::time::Instant;

/// The build has no time zones of a system.
fn system(name: &str) -> Option<TimeZone> {
    let rules = match name {
        "Europe/Berlin" => "CET-1CEST,M3.5.0,M10.5.0/3",
        "America/New_York" => "EST5EDT,M3.2.0,M11.1.0",
        "America/Sao_Paulo" => "BRT3",
        _ => return None,
    };
    TimeZone::posix(rules).ok()
}

const OUTLOOK: &str = "BEGIN:VTIMEZONE\nTZID:W. Europe Standard Time\n\
    BEGIN:STANDARD\nDTSTART:16010101T030000\nTZOFFSETFROM:+0200\nTZOFFSETTO:+0100\n\
    RRULE:FREQ=YEARLY;BYDAY=-1SU;BYMONTH=10\nEND:STANDARD\n\
    BEGIN:DAYLIGHT\nDTSTART:16010101T020000\nTZOFFSETFROM:+0100\nTZOFFSETTO:+0200\n\
    RRULE:FREQ=YEARLY;BYDAY=-1SU;BYMONTH=3\nEND:DAYLIGHT\nEND:VTIMEZONE\n";

fn event(lines: &str) -> String {
    format!("BEGIN:VEVENT\nUID:1\n{lines}\nEND:VEVENT\n")
}

fn read(raw: &str) -> Series {
    Series::read(raw.as_bytes(), &Zones::with(OUTLOOK.as_bytes(), system))
}

fn time(day: &str) -> Timestamp {
    let day: Date = day.parse().unwrap();
    Point::Day(day).moment(&TimeZone::UTC)
}

/// All dates from the first day to before the second one, for a user in Berlin.
fn dates(raw: &str, from: &str, until: &str) -> (Vec<String>, bool) {
    let home = system("Europe/Berlin").unwrap();
    let steps = &mut STEPS.clone();
    let (found, whole) = read(raw).dates(time(from), time(until), &home, steps);
    let show = |point: Point| match point {
        Point::Day(day) => day.to_string(),
        Point::Time(time) => time.strftime("%m-%dT%H:%M").to_string(),
    };
    let found = found.iter().map(|one| match one.start == one.end {
        true => show(one.start),
        false => format!("{}/{}", show(one.start), show(one.end)),
    });
    (found.collect(), whole)
}

#[test]
fn a_file_is_taken_apart_without_changing_a_byte() {
    // Folded in the middle of a letter, with both kinds of line ends and an unknown property.
    let first = b"BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:K\xc3\r\n \xa4se\\, gro\xc3\x9f\r\nX-ODD;A=\"b:c\":d\r\n\
        BEGIN:VALARM\r\nUID:no\r\nEND:VALARM\r\nEND:VEVENT\r\n";
    let second = b"begin:vevent\nUID:b\nend:vevent\n";
    let changed = b"BEGIN:VEVENT\r\nRECURRENCE-ID:20270101T090000Z\r\nUID:a\r\nEND:VEVENT\r\n";
    let nameless = b"BEGIN:VEVENT\nDTSTART:20270101\nSUMMARY:x\nEND:VEVENT\n";
    let file = [
        &b"\xef\xbb\xbfBEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:c\r\nEND:VTODO\r\n"[..],
        OUTLOOK.as_bytes(),
        first,
        second,
        changed,
        nameless,
        b"END:VCALENDAR\r\n",
    ]
    .concat();
    let found = split(&file).unwrap();
    assert_eq!(found.zones, OUTLOOK.as_bytes());
    let events: Vec<_> = found.events.iter().collect();
    let [(nameless_id, raw), (a, both), (b, other)] = events[..] else {
        panic!("{events:?}");
    };
    assert_eq!(
        (nameless_id.contains("20270101"), &raw[..]),
        (true, &nameless[..])
    );
    assert_eq!(
        (&**a, &both[..]),
        ("a", &[&first[..], changed].concat()[..])
    );
    assert_eq!((&**b, &other[..]), ("b", &second[..]));
    let title = b"DTSTART:20270101\r\nSUMMARY:K\xc3\r\n \xa4se\r\n";
    let raw = [b"BEGIN:VEVENT\r\n", &title[..], b"END:VEVENT\r\n"].concat();
    let series = Series::read(&raw, &Zones::with(b"", system));
    assert_eq!(series.parts[0].title, "Käse");
}

#[test]
fn a_file_without_its_end_is_refused() {
    let whole = format!("BEGIN:VCALENDAR\n{}END:VCALENDAR\n", event("SUMMARY:x"));
    assert_eq!(split(whole.as_bytes()).unwrap().events.len(), 1);
    // The last line feed says nothing.
    for end in 0..whole.len() - 1 {
        assert_eq!(split(&whole.as_bytes()[..end]), None, "{end}");
    }
    let empty = b"BEGIN:VCALENDAR\nEND:VCALENDAR";
    assert_eq!(split(empty), Some(File::default()));
    for other in ["", "<html></html>", "BEGIN:VCARD\nEND:VCARD\n", "\n\n"] {
        assert_eq!(split(other.as_bytes()), None, "{other}");
    }
}

#[test]
fn an_event_that_is_too_large_is_named_and_not_cut() {
    let long = event(&format!("SUMMARY:{}", "a".repeat(LARGEST)));
    let small = event("SUMMARY:x");
    let half = event(&format!("SUMMARY:{}", "a".repeat(LARGEST / 2))).replace("UID:1", "UID:2");
    let file = format!("BEGIN:VCALENDAR\n{small}{half}{long}{half}{half}{small}END:VCALENDAR\n");
    let found = split(file.as_bytes()).unwrap();
    assert_eq!(found.events["2"].len(), 3 * half.len());
    assert_eq!(found.events.len(), 1);
    assert_eq!(found.large.iter().collect::<Vec<_>>(), ["1"]);
}

#[test]
fn only_a_new_stamp_is_no_change() {
    let old = event("DTSTAMP:20270101T000000Z\nSUMMARY:x");
    let new = event("DTSTAMP;X=1:20270102T000000Z\nSUMMARY:x");
    assert_eq!(mark(old.as_bytes()), mark(new.as_bytes()));
    let other = event("DTSTAMP:20270101T000000Z\nSUMMARY:y");
    assert_ne!(mark(old.as_bytes()), mark(other.as_bytes()));
}

#[test]
fn texts_are_read_and_those_of_an_alarm_are_not() {
    let raw = event(
        "summary;LANGUAGE=de:Eins\\, zwei\\ndrei\nLOCATION;ALTREP=\"http://a.test/;x:y\":Raum\\; 5\n\
        DESCRIPTION:a\\\\b\nDTSTART:20270101T090000Z\nBEGIN:VALARM\nDESCRIPTION:no\n\
        DTSTART:20280101T090000Z\nEND:VALARM",
    );
    let series = read(&raw);
    let part = &series.parts[0];
    assert_eq!(
        (&*part.title, &*part.place, &*part.text),
        ("Eins, zwei\ndrei", "Raum; 5", "a\\b")
    );
    assert!(!series.unsure && series.lost == 0);
    assert_eq!(dates(&raw, "2026-01-01", "2029-01-01").0, ["01-01T09:00"]);
}

#[test]
fn hard_dates_are_right() {
    let berlin = |rest: &str| format!("DTSTART;TZID=Europe/Berlin:{rest}");
    let windows = "DTSTART;TZID=W. Europe Standard Time:20270326T090000\nRRULE:FREQ=DAILY;COUNT=4";
    for (lines, from, until, expected) in [
        // The clocks change on 28 March and on 31 October 2027.
        (berlin("20270327T023000\nRRULE:FREQ=DAILY"), "2027-03-27", "2027-03-30",
            "03-27T01:30 03-28T01:30 03-29T00:30"),
        (berlin("20271030T023000\nRRULE:FREQ=DAILY"), "2027-10-30", "2027-11-02",
            "10-30T00:30 10-31T00:30 11-01T01:30"),
        (windows.into(), "2027-03-01", "2027-05-01",
            "03-26T08:00 03-27T08:00 03-28T07:00 03-29T07:00"),
        (berlin("20270327T220000\nDURATION:PT8H\nRRULE:FREQ=DAILY;COUNT=1"), "2027-03-01", "2027-04-01",
            "03-27T21:00/03-28T05:00"),
        (berlin("20270327T120000\nDURATION:P1D"), "2027-03-01", "2027-04-01",
            "03-27T11:00/03-28T10:00"),
        (berlin("20270105T130000\nDTEND;TZID=America/New_York:20270105T150000"), "2027-01-01", "2027-02-01",
            "01-05T12:00/01-05T20:00"),
        // A time without a zone is that of the user.
        ("DTSTART:20270701T090000".into(), "2027-01-01", "2028-01-01", "07-01T07:00"),
        // The end of a rule is part of it, in UTC, on the clock and as a day.
        (berlin("20270104T090000\nRRULE:FREQ=WEEKLY;UNTIL=20270111T080000Z"), "2027-01-01", "2028-01-01",
            "01-04T08:00 01-11T08:00"),
        (berlin("20270104T090000\nRRULE:FREQ=WEEKLY;UNTIL=20270111T075959Z"), "2027-01-01", "2028-01-01",
            "01-04T08:00"),
        (berlin("20270104T090000\nRRULE:FREQ=WEEKLY;UNTIL=20270111"), "2027-01-01", "2028-01-01",
            "01-04T08:00 01-11T08:00"),
        // Whole days, with an end that does not belong to them.
        ("DTSTART;VALUE=DATE:20270108\nDTEND;VALUE=DATE:20270111\nRRULE:FREQ=WEEKLY;UNTIL=20270115".into(),
            "2027-01-01", "2028-01-01", "2027-01-08/2027-01-11 2027-01-15/2027-01-18"),
        ("DTSTART;VALUE=DATE:20270108\nDTEND;VALUE=DATE:20270108".into(), "2027-01-01", "2028-01-01",
            "2027-01-08/2027-01-09"),
        ("DTSTART:20270101\nDTEND:20280101".into(), "2027-06-01", "2027-06-02", "2027-01-01/2028-01-01"),
        ("DTSTART:20270101\nDTEND:20270601".into(), "2027-06-02", "2027-06-03", ""),
        ("DTSTART:20240229\nRRULE:FREQ=YEARLY".into(), "2024-01-01", "2033-01-01",
            "2024-02-29/2024-03-01 2028-02-29/2028-03-01 2032-02-29/2032-03-01"),
        ("DTSTART:20270131\nRRULE:FREQ=MONTHLY".into(), "2027-01-01", "2027-06-01",
            "2027-01-31/2027-02-01 2027-03-31/2027-04-01 2027-05-31/2027-06-01"),
        ("DTSTART:20270131\nRRULE:FREQ=MONTHLY;BYMONTHDAY=-1;COUNT=2".into(), "2027-01-01", "2028-01-01",
            "2027-01-31/2027-02-01 2027-02-28/2027-03-01"),
        ("DTSTART:20270129\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=2".into(),
            "2027-01-01", "2028-01-01", "2027-01-29/2027-01-30 2027-02-26/2027-02-27"),
        ("DTSTART:20270601\nRRULE:FREQ=MONTHLY;BYDAY=TU,-1MO".into(), "2027-06-20", "2027-07-02",
            "2027-06-22/2027-06-23 2027-06-28/2027-06-29 2027-06-29/2027-06-30"),
        // The start of an event is always its first date, also if it does not fit.
        ("DTSTART:20270106T090000Z\nRRULE:FREQ=WEEKLY;BYDAY=MO;COUNT=3".into(), "2027-01-01", "2028-01-01",
            "01-06T09:00 01-11T09:00 01-18T09:00"),
        ("DTSTART:20270106T090000Z\nRRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30".into(), "2027-01-01", "2090-01-01",
            "01-06T09:00"),
        // Dates that are left out, in any way that servers write them, and dates that are added.
        (berlin("20270104T090000\nRRULE:FREQ=WEEKLY;COUNT=4\nEXDATE:20270104T080000Z\n\
            EXDATE;VALUE=DATE:20270111\nEXDATE;TZID=America/New_York:20270118T030000"),
            "2027-01-01", "2028-01-01", "01-25T08:00"),
        ("DTSTART:20270104\nRRULE:FREQ=DAILY;COUNT=3\nEXDATE:20270105T000000".into(),
            "2027-01-01", "2028-01-01", "2027-01-04/2027-01-05 2027-01-06/2027-01-07"),
        ("DTSTART:20270104T090000Z\nDTEND:20270104T100000Z\n\
            RDATE;VALUE=PERIOD:20270106T090000Z/PT3H,20270107T090000Z/20270107T093000Z\nRDATE:20270104T090000Z".into(),
            "2027-01-01", "2028-01-01",
            "01-04T09:00/01-04T10:00 01-06T09:00/01-06T12:00 01-07T09:00/01-07T09:30"),
        ("DTSTART:20270104T090000Z\nSTATUS:CANCELLED".into(), "2027-01-01", "2028-01-01", ""),
        ("DTSTART:19900101T090000Z\nRRULE:FREQ=DAILY;COUNT=13515".into(), "2026-12-30", "2028-01-01",
            "12-30T09:00 12-31T09:00 01-01T09:00"),
    ] {
        let (found, whole) = dates(&event(&lines), from, until);
        assert_eq!((found.join(" "), whole), (expected.into(), true), "{lines}");
    }
}

#[test]
fn a_changed_date_takes_the_place_of_the_old_one() {
    let series =
        event("DTSTART;TZID=Europe/Berlin:20270104T090000\nRRULE:FREQ=WEEKLY;COUNT=4\nSUMMARY:old");
    let moved = event("RECURRENCE-ID:20270104T080000Z\nDTSTART:20270310T150000Z\nSUMMARY:new");
    let gone = event(
        "RECURRENCE-ID;TZID=Europe/Berlin:20270111T090000\nDTSTART:20270111T080000Z\nSTATUS:CANCELLED",
    );
    let all = [&*moved, &series, &gone].concat();
    let found = |from, until| dates(&all, from, until).0;
    assert_eq!(
        found("2027-01-01", "2027-02-01"),
        ["01-18T08:00", "01-25T08:00"]
    );
    assert_eq!(found("2027-03-01", "2027-04-01"), ["03-10T15:00"]);
    // Without its series, as in an invitation to one date.
    assert_eq!(dates(&moved, "2027-01-01", "2028-01-01").0, ["03-10T15:00"]);
    let read = read(&all);
    let (days, _) = read.dates(
        time("2027-03-01"),
        time("2027-04-01"),
        &TimeZone::UTC,
        &mut STEPS.clone(),
    );
    assert_eq!(read.parts[days[0].part].title, "new");
}

#[test]
fn what_cannot_be_read_is_said_and_shown_as_far_as_possible() {
    for (lines, expected) in [
        ("RRULE:FREQ=WEEKLY;X-NEW=1", "01-04T09:00"),
        ("RRULE:FREQ=WEEKLY;INTERVAL=0", "01-04T09:00"),
        ("RRULE:FREQ=MONTHLY;BYMONTHDAY=0", "01-04T09:00"),
        ("RRULE:FREQ=YEARLY;RSCALE=CHINESE", "01-04T09:00"),
        ("RRULE:", "01-04T09:00"),
        ("EXDATE:tomorrow", "01-04T09:00"),
        ("EXRULE:FREQ=DAILY", "01-04T09:00"),
        ("DURATION:1 hour", "01-04T09:00"),
        (
            "RECURRENCE-ID;RANGE=THISANDFUTURE:20270104T090000Z",
            "01-04T09:00",
        ),
    ] {
        let raw = event(&format!("DTSTART:20270104T090000Z\n{lines}"));
        assert!(read(&raw).unsure, "{lines}");
        assert_eq!(read(&raw).end(&mut STEPS.clone()), None);
        assert_eq!(
            dates(&raw, "2027-01-01", "2028-01-01").0.join(" "),
            expected,
            "{lines}"
        );
    }
    // Then it is the time of the user, which is better than no event.
    let raw = event("DTSTART;TZID=Nowhere:20270104T090000");
    assert!(read(&raw).unsure);
    assert_eq!(dates(&raw, "2027-01-01", "2028-01-01").0, ["01-04T08:00"]);
    for start in [
        "",
        "DTSTART:",
        "DTSTART:20270230",
        "DTSTART:20270101T250000Z",
        "DTSTART:2027é101",
    ] {
        let series = read(&event(start));
        assert_eq!((series.parts.len(), series.lost), (0, 1), "{start}");
        assert_eq!(series.end(&mut STEPS.clone()), None);
    }
}

#[test]
fn an_event_ends_after_its_last_date_or_never() {
    let end = |lines: &str| read(&event(lines)).end(&mut STEPS.clone());
    let day = |day| Some(time(day));
    assert_eq!(end("DTSTART:20270101\nDTEND:20270104"), day("2027-01-06"));
    assert_eq!(
        end("DTSTART:20270101\nRRULE:FREQ=WEEKLY;COUNT=2"),
        day("2027-01-11")
    );
    assert_eq!(
        end("DTSTART:20270101\nRRULE:FREQ=WEEKLY;UNTIL=20270109"),
        day("2027-01-11")
    );
    assert_eq!(end("DTSTART:20270101\nRDATE:20280101"), day("2028-01-04"));
    assert_eq!(end("DTSTART:20270101\nRRULE:FREQ=WEEKLY"), None);
    // Nobody counted that far.
    assert_eq!(end("DTSTART:20270101\nRRULE:FREQ=DAILY;COUNT=1001"), None);
}

#[test]
fn nothing_takes_long() {
    let all = |most: u32| {
        (0..most)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(",")
    };
    let (hours, sixty) = (all(24), all(60));
    let added: Vec<_> = (0..40_000)
        .map(|n| {
            format!(
                "2027{:02}{:02}T{:02}{:02}00Z",
                n % 12 + 1,
                n % 28 + 1,
                n % 24,
                n % 60
            )
        })
        .collect();
    let every =
        format!("BYDAY=MO,TU,WE,TH,FR,SA,SU;BYHOUR={hours};BYMINUTE={sixty};BYSECOND={sixty}");
    for (lines, whole) in [
        ("RRULE:FREQ=SECONDLY;COUNT=1000000000".to_owned(), false),
        ("RRULE:FREQ=SECONDLY;BYSETPOS=2".into(), false),
        (
            "RRULE:FREQ=SECONDLY;BYMONTH=2;BYMONTHDAY=30;COUNT=2".into(),
            true,
        ),
        ("RRULE:FREQ=MINUTELY;BYMONTH=2;BYMONTHDAY=30".into(), true),
        (format!("RRULE:FREQ=YEARLY;{every}"), false),
        (format!("RRULE:FREQ=YEARLY;BYSETPOS=-1;{every}"), false),
        ("RRULE:FREQ=YEARLY;INTERVAL=4294967295".into(), true),
        ("RRULE:FREQ=DAILY\nDURATION:P4294967295W".into(), true),
        ("RRULE:FREQ=DAILY;UNTIL=99991231".into(), true),
        ("RRULE:FREQ=MONTHLY;COUNT=2\n".repeat(30_000), false),
        (format!("RDATE:{}", added.join(",")), true),
        (
            format!("RRULE:FREQ=HOURLY\nEXDATE:{}", added.join(",")),
            true,
        ),
    ] {
        for start in [
            "00010101T000000Z",
            "19700101T000000Z",
            "20270101T000000Z",
            "99991231T235959Z",
        ] {
            let raw = event(&format!("DTSTART:{start}\n{lines}"));
            assert!(raw.len() < LARGEST);
            let begin = Instant::now();
            let (found, complete) = dates(&raw, "2027-06-01", "2027-06-02");
            read(&raw).end(&mut STEPS.clone());
            let took = begin.elapsed().as_millis();
            let lines = &lines[..lines.len().min(60)];
            assert!(took < 5000, "{start} {lines}: {took} ms");
            assert!(found.len() <= DATES);
            if start.starts_with("2027") {
                assert_eq!(complete, whole, "{lines}");
            }
        }
    }
}

#[test]
fn damage_never_panics() {
    let good = [
        event(
            "DTSTART;TZID=Europe/Berlin:20270104T090000\nDTEND:20270104T100000Z\nRRULE:FREQ=MONTHLY;BYDAY=-1MO,2TU;BYSETPOS=1,-1;UNTIL=20290101T000000Z\nEXDATE:20270201T080000Z",
        ),
        event(
            "DTSTART:20270104\nDURATION:P1W2DT3H4M5S\nRDATE;VALUE=PERIOD:20270106T090000Z/PT3H\nRRULE:FREQ=YEARLY;BYWEEKNO=-53,1;WKST=SU;COUNT=9",
        ),
        event(
            "RECURRENCE-ID:20270104T080000Z\nDTSTART;TZID=W. Europe Standard Time:20270104T110000",
        ),
    ];
    // The same numbers every time.
    let mut seed = 7_u64;
    let mut below = |most: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % most
    };
    let signs = b"0123456789;:=,-+/\\\"\r\n TZP\xc3\xa4\0";
    let mut damage = |text: &str| {
        let mut bytes = text.as_bytes().to_vec();
        for _ in 0..=below(3) {
            let at = below(bytes.len());
            match below(3) {
                0 => bytes[at] = signs[below(signs.len())],
                1 => drop(bytes.drain(at..(at + below(9)).min(bytes.len() - 1))),
                _ => {
                    let from = below(bytes.len());
                    let copy = bytes[from..(from + below(60)).min(bytes.len())].to_vec();
                    bytes.splice(at..at, copy);
                }
            }
        }
        bytes
    };
    let (mut parts, mut whole) = (0, 0);
    for round in 0..3000 {
        let raw = damage(&good[round % good.len()]);
        let zones = damage(OUTLOOK);
        let file = [b"BEGIN:VCALENDAR\n", &zones[..], &raw, b"END:VCALENDAR\n"].concat();
        split(&file);
        let zones = Zones::with(&zones, system);
        let (series, steps) = (Series::read(&raw, &zones), &mut STEPS.clone());
        series.dates(
            time("2027-01-01"),
            time("2028-01-01"),
            &TimeZone::UTC,
            steps,
        );
        series.end(steps);
        parts += series.parts.len();
        whole += usize::from(!series.unsure);
    }
    // Otherwise this test would try nothing.
    assert!(parts > 1000 && whole > 500, "{parts} {whole}");
}
