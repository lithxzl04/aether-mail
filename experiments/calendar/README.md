# Dates of repeating events

Independent Cargo workspace with a separate lockfile. It compares Aether's own [crates/calendar](../../crates/calendar) and two libraries, `calcard-next` and `ical-rs`, with `python-dateutil`. All calendars are invented. Neither library is part of Aether. The results are in [K6](../../.agents/research/calendar.md#k6--the-dates-of-a-series--2026-12-30).

It needs Python with `dateutil` and the time zones of the system. From this folder, with Cargo's output outside the repository:

```sh
cargo build --locked
python3 trial.py $CARGO_TARGET_DIR/debug/aether-calendar-trial OUT 20000
python3 hard.py $CARGO_TARGET_DIR/debug/aether-calendar-trial [hard] [hostile] [damaged]
```

- `trial.py` makes random rules, rules whose start does not fit them, and whole series in real time zones with dates that were left out, added and moved. The same number gives the same cases. It writes the wrong ones into the folder `OUT`, one in a line. 20,000 take under a minute.
- `hard.py` has cases with dates that were worked out by hand, hostile ones that only have to end soon, and good ones with some bytes changed.

`dateutil` is not always right either:

- It begins the first week of a rule at the start of the event and not at the start of the week. That matters with `BYSETPOS`.
- Around New Year it does not count weeks from the end of the year in all cases, and takes 2 January 2050 for week 53 of the year before, which had 52.
- Without a number of dates it does not count a start that does not fit the rule. The trial adds it.
