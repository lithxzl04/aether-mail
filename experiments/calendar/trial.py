"""Compares the dates that three programs find with python-dateutil, for random rules and for cases
that are known to be hard. All calendars are invented. See README.md."""
import collections
import datetime as dt
import json
import multiprocessing
import random
import subprocess
import sys
import zoneinfo

from dateutil import rrule

PROGRAMS = ["ours", "calcard", "icalrs"]
DAYS = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
FREQUENCIES = ["YEARLY", "MONTHLY", "WEEKLY", "DAILY", "HOURLY", "MINUTELY", "SECONDLY"]
ZONES = [
    "Europe/Berlin", "America/New_York", "Australia/Lord_Howe", "America/Sao_Paulo",
    "Africa/Casablanca", "Asia/Tehran", "Pacific/Apia", "Europe/Dublin", "Asia/Kolkata",
    "Pacific/Chatham",
]
UTC = dt.timezone.utc
# As many as the programs print.
MOST = 1000
# Otherwise dateutil searches until the year 9999 for a rule that never fits.
dt.MAXYEAR = 2110


def seconds(at):
    return int(at.replace(tzinfo=at.tzinfo or UTC).timestamp())


def stamp(at, whole=False):
    return at.strftime("%Y%m%d" if whole else "%Y%m%dT%H%M%S")


def calendar(*events, zones=""):
    """Events are lists of lines."""
    body = "".join(
        "BEGIN:VEVENT\r\nUID:1\r\nDTSTAMP:20260101T000000Z\r\n"
        + "".join(line + "\r\n" for line in event)
        + "END:VEVENT\r\n"
        for event in events
    )
    return f"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:trial\r\n{zones}{body}END:VCALENDAR\r\n"


def some(rng, all_, most):
    return rng.sample(all_, rng.randint(1, min(most, len(all_))))


def rule(rng):
    """The parts of a random rule that the standard allows with this frequency."""
    frequency = rng.choices(FREQUENCIES, [6, 6, 5, 4, 2, 1, 1])[0]
    parts = {"FREQ": frequency}
    if rng.random() < 0.5:
        parts["INTERVAL"] = rng.choice([1, 2, 2, 3, 4, 5, 6, 7, 10, 13, 25, 90])
    if rng.random() < 0.4:
        parts["WKST"] = rng.choice(DAYS)
    signed = lambda most: [n for n in range(-most, most + 1) if n]
    sub = frequency in ("HOURLY", "MINUTELY", "SECONDLY")
    if rng.random() < 0.35:
        parts["BYMONTH"] = some(rng, range(1, 13), 4)
    if frequency == "YEARLY" and rng.random() < 0.2:
        parts["BYWEEKNO"] = some(rng, signed(53), 4)
        # Without a day the standard and dateutil mean different ones, which `hard` looks at.
        parts["BYDAY"] = some(rng, DAYS, 3)
    elif frequency == "YEARLY" and rng.random() < 0.2:
        parts["BYYEARDAY"] = some(rng, signed(366), 5)
    if frequency != "WEEKLY" and "BYWEEKNO" not in parts and rng.random() < 0.3:
        parts["BYMONTHDAY"] = some(rng, signed(31), 5)
    if "BYDAY" not in parts and rng.random() < 0.45:
        if frequency in ("YEARLY", "MONTHLY") and rng.random() < 0.6:
            most = 5 if frequency == "MONTHLY" or "BYMONTH" in parts else 53
            parts["BYDAY"] = [f"{rng.choice(signed(most))}{day}" for day in some(rng, DAYS, 3)]
        else:
            parts["BYDAY"] = some(rng, DAYS, 5)
    for name, all_, chance in [
        ("BYHOUR", range(24), 0.5 if sub else 0.12),
        ("BYMINUTE", range(60), 0.12),
        ("BYSECOND", range(60), 0.08),
    ]:
        if rng.random() < chance:
            parts[name] = some(rng, all_, 4)
    limits = {"YEARLY": 20, "MONTHLY": 10, "WEEKLY": 5, "DAILY": 4}
    if any(name.startswith("BY") for name in parts) and rng.random() < 0.25:
        parts["BYSETPOS"] = some(rng, signed(limits.get(frequency, 3)), 3)
    return parts


def text(parts):
    write = lambda value: ",".join(map(str, value)) if isinstance(value, list) else str(value)
    return ";".join(f"{name}={write(value)}" for name, value in parts.items())


def start(rng):
    day = dt.datetime(1995, 1, 1) + dt.timedelta(days=rng.randrange(12000))
    return day.replace(
        hour=rng.randrange(24), minute=rng.choice([0, 0, 15, 30, 59]), second=rng.choice([0, 0, 0, 17])
    )


def first(parts, at):
    """The first date of a rule from this time on."""
    try:
        return next(iter(rrule.rrulestr(text(parts), dtstart=at)), None)
    except ValueError:
        # dateutil saw at once that it never fits.
        return None


def synced(rng, parts):
    """A start that is the first date of the rule, or None. The standard leaves the others open."""
    at = start(rng)
    for _ in range(3):
        date = first(parts, at)
        if date is None or date == at:
            return date
        at = date
    return None


def one_start(seed):
    """A rule whose start does not fit it. The start still counts as its first date."""
    return one_rule(seed, False)


def one_rule(seed, fits=True):
    """A random rule on a clock without a zone."""
    rng = random.Random(seed)
    while True:
        parts = rule(rng)
        if parts["FREQ"] in ("HOURLY", "MINUTELY", "SECONDLY"):
            # dateutil takes minutes for a rare one.
            for name in ("BYMONTH", "BYMONTHDAY", "BYDAY")[parts["FREQ"] == "HOURLY":]:
                parts.pop(name, None)
            most = {"HOURLY": 1, "MINUTELY": 1}.get(parts["FREQ"], 1)
            for name in ("BYMINUTE", "BYSECOND"):
                most *= len(parts.get(name, [0]))
            if "BYSETPOS" in parts and (parts["FREQ"] != "HOURLY" or most < 3):
                del parts["BYSETPOS"]
        at = synced(rng, parts)
        if at and not fits:
            at -= dt.timedelta(days=rng.randrange(1, 40), hours=rng.randrange(24))
            if first(parts, at) in (None, at):
                continue
        if at:
            break
    span = {"YEARLY": 9000, "MONTHLY": 2500, "WEEKLY": 900, "DAILY": 300}.get(parts["FREQ"], 3)
    window = [at - dt.timedelta(days=rng.randrange(400)), None]
    ending = rng.random()
    if ending < 0.3:
        parts["COUNT"] = rng.randint(1, 60)
    elif ending < 0.55:
        until = at + dt.timedelta(days=rng.randrange(span + 1), hours=rng.randrange(24))
        parts["UNTIL"] = stamp(until)
    elif ending < 0.8:
        # Far from the start, where a program has to leave out what comes before.
        window[0] = at + dt.timedelta(days=rng.randrange(span * 2))
    window[1] = max(window[0], at) + dt.timedelta(days=span)
    dates = []
    if not fits:
        if window[0] <= at < window[1]:
            dates.append(seconds(at))
        if "COUNT" in parts:
            parts["COUNT"] -= 1
    # Without a number dateutil goes on for ever.
    rest = rrule.rrulestr(text(parts), dtstart=at) if parts.get("COUNT") != 0 else rrule.rruleset()
    if not fits and "COUNT" in parts:
        parts["COUNT"] += 1
    for one in rest.xafter(window[0], MOST + 1, inc=True):
        if one >= window[1]:
            break
        dates.append(seconds(one))
    if len(dates) >= MOST:
        window[1] = dt.datetime.fromtimestamp(dates[MOST - 1], UTC).replace(tzinfo=None)
        dates = dates[: MOST - 1]
    lines = [f"DTSTART:{stamp(at)}", f"RRULE:{text(parts)}"]
    return {
        "id": f"{'rule' if fits else 'start'} {seed}", "ics": calendar(lines), "from": seconds(window[0]),
        "until": seconds(window[1]), "want": dates, "parts": parts,
    }


def place(at, zone):
    """The moment of a time on the clock. One that is left out counts as if the clocks had not changed
    yet, and one that comes twice is the first."""
    return seconds(at.replace(tzinfo=zone, fold=0))


def one_set(seed):
    """A series in a real zone, with dates that were added, left out and moved."""
    rng = random.Random(seed)
    name = rng.choice(ZONES)
    zone = zoneinfo.ZoneInfo(name)
    while True:
        parts = rule(rng)
        if parts["FREQ"] not in ("HOURLY", "MINUTELY", "SECONDLY"):
            at = synced(rng, parts)
            if at:
                break
    span = {"YEARLY": 4000, "MONTHLY": 1500, "WEEKLY": 700}.get(parts["FREQ"], 400)
    end = at + dt.timedelta(days=span)
    # No more dates than are looked at below.
    few = list(rrule.rrulestr(text(parts), dtstart=at).xafter(at, 400, inc=True))
    end = min(end, few[-1]) if len(few) == 400 else end
    ending = rng.random()
    if ending < 0.3:
        parts["COUNT"] = rng.randint(1, 60)
    elif ending < 0.7:
        # In UTC, as the standard wants it.
        until = at + dt.timedelta(days=rng.randrange((end - at).days + 1), hours=rng.randrange(24))
        until = dt.datetime.fromtimestamp(place(until, zone), UTC)
        parts["UNTIL"] = stamp(until) + "Z"
    plain = {name: value for name, value in parts.items() if name != "UNTIL"}
    dates = []
    for one in rrule.rrulestr(text(plain), dtstart=at).xafter(at, 9999, inc=True):
        # Another day than on the clock in UTC.
        if one >= end + dt.timedelta(days=2) or ("UNTIL" in parts and place(one, zone) > seconds(until)):
            break
        dates.append(one)
    lines = [f"DTSTART;TZID={name}:{stamp(at)}", f"RRULE:{text(parts)}"]
    gone = set()
    for one in rng.sample(dates, rng.randint(0, min(4, len(dates)))):
        gone.add(one)
        way = rng.random()
        if way < 0.6:
            lines.append(f"EXDATE;TZID={name}:{stamp(one)}")
        else:
            lines.append(f"EXDATE:{stamp(dt.datetime.fromtimestamp(place(one, zone), UTC))}Z")
    days = max((end - at).days, 1)
    added = [at + dt.timedelta(days=rng.randrange(days), hours=rng.randrange(24)) for _ in range(rng.randrange(3))]
    if added:
        lines.append(f"RDATE;TZID={name}:" + ",".join(map(stamp, added)))
    events, want = [lines], []
    rest = [one for one in dates if one not in gone and one not in added]
    changed = rng.sample(rest, rng.randint(0, min(3, len(rest))))
    for one in changed:
        gone.add(one)
        event = [f"RECURRENCE-ID;TZID={name}:{stamp(one)}"]
        if rng.random() < 0.5:
            event[0] = f"RECURRENCE-ID:{stamp(dt.datetime.fromtimestamp(place(one, zone), UTC))}Z"
        moved = one + dt.timedelta(days=rng.randint(-20, 20), minutes=rng.randrange(1440))
        event.append(f"DTSTART;TZID={name}:{stamp(moved)}")
        want.append(place(moved, zone))
        events.append(event)
    window = [seconds(at) - 86400 * 30, seconds(end)]
    if rng.random() < 0.4:
        window[0] = seconds(at + dt.timedelta(days=rng.randrange(days)))
    kept = set(place(one, zone) for one in dates + added if one not in gone)
    want = sorted(one for one in list(kept) + want if window[0] <= one < window[1])
    return {
        "id": f"set {seed}", "ics": calendar(*events), "from": window[0], "until": window[1],
        "want": want, "parts": parts,
    }


def run(cases):
    """The answers of all three, from several copies of the program at once."""
    parts = [cases[at::4] for at in range(4)]
    work = [
        subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        for _ in parts
    ]
    write = lambda case: json.dumps({name: case[name] for name in ("id", "ics", "from", "until")})
    with multiprocessing.pool.ThreadPool(4) as pool:
        asked = [(one, "\n".join(map(write, part)) + "\n") for one, part in zip(work, parts) if part]
        out = pool.map(lambda pair: pair[0].communicate(pair[1])[0], asked)
    for one in work:
        one.stdin.closed or one.stdin.close()
    return {answer["id"]: answer for part in out for answer in map(json.loads, part.splitlines())}


def kind(case, answer):
    """What a wrong case has in it. The first three are explained in the README."""
    parts = case["parts"]
    if answer["notes"]:
        return f"says so: {answer['notes']}"
    if parts["FREQ"] == "WEEKLY" and "BYSETPOS" in parts:
        return "WEEKLY with BYSETPOS, where dateutil begins the first week at the start"
    if "BYWEEKNO" in parts:
        return "BYWEEKNO, where the standard is open around New Year"
    return "+".join(part for part in parts if part.startswith("BY")) + " " + parts["FREQ"]


def tell(cases, answers, name):
    """How many cases each program has right, and which parts the wrong ones have."""
    print(f"\n== {name}: {len(cases)} cases, {sum(len(case['want']) for case in cases)} dates")
    for program in PROGRAMS:
        wrong, notes, times = [], collections.Counter(), []
        for case in cases:
            answer = answers[case["id"]][program]
            times.append(answer["time"])
            notes[answer["notes"]] += bool(answer["notes"])
            if [one[0] for one in answer["dates"]] != case["want"]:
                wrong.append(case)
        kinds = collections.Counter(kind(case, answers[case["id"]][program]) for case in wrong)
        times.sort()
        print(
            f"{program:8} right {len(cases) - len(wrong)}, wrong {len(wrong)}, "
            f"median {times[len(times) // 2]} µs, longest {times[-1]} µs, {dict(notes)}"
        )
        for name_, count in kinds.most_common(8):
            print(f"    {count:5} {name_}")
        with open(f"{sys.argv[2]}/{name}-{program}.jsonl", "w") as out:
            for case in wrong:
                print(json.dumps({**case, "got": answers[case["id"]][program]}), file=out)


if __name__ == "__main__":
    many = int(sys.argv[3])
    with multiprocessing.Pool(4) as pool:
        for name, make, number in [("rules", one_rule, many), ("starts", one_start, many // 4), ("sets", one_set, many // 2)]:
            cases = pool.map(make, range(number), chunksize=50)
            tell(cases, run(cases), name)
