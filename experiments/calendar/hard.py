"""Cases that are known to be hard, with the dates that a person worked out, and hostile ones, which
only have to end soon. Uses the program and the helpers of trial.py."""
import json
import os
import random
import subprocess
import sys
import threading
import time

from trial import PROGRAMS, calendar, dt, seconds

OUTLOOK = (
    "BEGIN:VTIMEZONE\r\nTZID:W. Europe Standard Time\r\n"
    "BEGIN:STANDARD\r\nDTSTART:16010101T030000\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\n"
    "RRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=-1SU;BYMONTH=10\r\nEND:STANDARD\r\n"
    "BEGIN:DAYLIGHT\r\nDTSTART:16010101T020000\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\n"
    "RRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=-1SU;BYMONTH=3\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\n"
)
# Brazil has no summer time since 2019, but this calendar does not know that.
OLD = (
    "BEGIN:VTIMEZONE\r\nTZID:America/Sao_Paulo\r\n"
    "BEGIN:DAYLIGHT\r\nDTSTART:19701101T000000\r\nTZOFFSETFROM:-0300\r\nTZOFFSETTO:-0200\r\n"
    "RRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU\r\nEND:DAYLIGHT\r\n"
    "BEGIN:STANDARD\r\nDTSTART:19700215T000000\r\nTZOFFSETFROM:-0200\r\nTZOFFSETTO:-0300\r\n"
    "RRULE:FREQ=YEARLY;BYMONTH=2;BYDAY=3SU\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n"
)
BERLIN = ";TZID=Europe/Berlin:"
EVERY = ",".join(map(str, range(60)))


def at(text):
    form = "%Y%m%dT%H%M%S" if "T" in text else "%Y%m%d"
    return seconds(dt.datetime.strptime(text, form))


def case(name, window, want, *events, zones=""):
    """Dates to expect are starts, or starts and ends, in UTC."""
    first, last = window.split()
    both = [tuple(map(at, (one.split("/") * 2)[:2])) for one in want.split()]
    return {
        "id": name, "ics": calendar(*events, zones=zones), "from": at(first), "until": at(last),
        "want": both, "ends": "/" in want,
    }


CASES = [
    case("A time that the clocks leave out", "20260328 20260331",
         "20260328T013000 20260329T013000 20260330T003000",
         [f"DTSTART{BERLIN}20260301T023000", "RRULE:FREQ=DAILY"]),
    case("The same, with a number of dates", "20260320 20260420",
         "20260328T013000 20260329T013000 20260330T003000",
         [f"DTSTART{BERLIN}20260328T023000", "RRULE:FREQ=DAILY;COUNT=3"]),
    case("A single event at such a time", "20260328 20260331", "20260329T013000",
         [f"DTSTART{BERLIN}20260329T023000"]),
    case("A time that comes twice", "20261024 20261027",
         "20261024T003000 20261025T003000 20261026T013000",
         [f"DTSTART{BERLIN}20261001T023000", "RRULE:FREQ=DAILY"]),
    case("A day that never was (Apia, 30 December 2011)", "20111227 20120101",
         "20111227T190000 20111228T190000 20111229T190000 20111230T190000 20111231T190000",
         ["DTSTART;TZID=Pacific/Apia:20111201T090000", "RRULE:FREQ=DAILY"]),
    case("09:00 stays 09:00 when the clocks change", "20261023 20261028",
         "20261023T070000 20261026T080000 20261027T080000",
         [f"DTSTART{BERLIN}20261005T090000", "RRULE:FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR"]),
    case("Another name of a zone", "20260701 20260702", "20260701T130000",
         ["DTSTART;TZID=US/Eastern:20260701T090000"]),
    case("A zone that only the calendar knows", "20260324 20260406",
         "20260324T080000 20260331T070000",
         ["DTSTART;TZID=W. Europe Standard Time:20260106T090000", "RRULE:FREQ=WEEKLY"], zones=OUTLOOK),
    case("The same at a time that is left out", "20260328 20260330", "20260329T013000",
         ["DTSTART;TZID=W. Europe Standard Time:20260329T023000"], zones=OUTLOOK),
    case("The same at a time that comes twice", "20261024 20261027", "20261025T003000",
         ["DTSTART;TZID=W. Europe Standard Time:20261025T023000"], zones=OUTLOOK),
    case("A calendar with old rules of a country", "20261201 20261202", "20261201T120000",
         ["DTSTART;TZID=America/Sao_Paulo:20261201T090000"], zones=OLD),
    case("A date left out by its time in UTC", "20260101 20260201",
         "20260105T080000 20260119T080000 20260126T080000",
         [f"DTSTART{BERLIN}20260105T090000", "RRULE:FREQ=WEEKLY", "EXDATE:20260112T080000Z"]),
    case("A date left out by its day only", "20260101 20260201",
         "20260105T080000 20260119T080000 20260126T080000",
         [f"DTSTART{BERLIN}20260105T090000", "RRULE:FREQ=WEEKLY", "EXDATE;VALUE=DATE:20260112"]),
    case("The first date left out", "20260101 20260201", "20260112T090000 20260119T090000",
         ["DTSTART:20260105T090000Z", "RRULE:FREQ=WEEKLY;COUNT=3", "EXDATE:20260105T090000Z"]),
    case("Dates that were added, one twice", "20260101 20260201",
         "20260105T090000 20260107T100000 20260112T090000",
         ["DTSTART:20260105T090000Z", "RRULE:FREQ=WEEKLY;COUNT=2", "RDATE:20260107T100000Z,20260112T090000Z"]),
    case("An added date with a length of its own", "20260101 20260201",
         "20260105T090000/20260105T100000 20260107T100000/20260107T130000",
         ["DTSTART:20260105T090000Z", "DTEND:20260105T100000Z",
          "RDATE;VALUE=PERIOD:20260107T100000Z/PT3H"]),
    case("A date that was moved into these days from far away", "20260601 20260701",
         "20260601T090000 20260610T150000",
         ["DTSTART:20260101T090000Z", "RRULE:FREQ=MONTHLY"],
         ["RECURRENCE-ID:20260101T090000Z", "DTSTART:20260610T150000Z"]),
    case("A date that was moved away", "20260201 20260301", "",
         ["DTSTART:20260101T090000Z", "RRULE:FREQ=MONTHLY"],
         ["RECURRENCE-ID:20260201T090000Z", "DTSTART:20260310T150000Z"]),
    case("A changed date whose series is not in the calendar", "20260201 20260301",
         "20260210T150000",
         ["RECURRENCE-ID:20260201T090000Z", "DTSTART:20260210T150000Z"]),
    case("A changed date that is named in another zone", "20260601 20260609",
         "20260602T100000 20260608T070000",
         [f"DTSTART{BERLIN}20260601T090000", "RRULE:FREQ=WEEKLY"],
         ["RECURRENCE-ID;TZID=America/New_York:20260601T030000", "DTSTART:20260602T100000Z"]),
    case("The last working day of a month", "20260101 20260501",
         "20260130T090000 20260227T090000 20260331T090000 20260430T090000",
         ["DTSTART:20260130T090000Z", "RRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1"]),
    case("The last day of a month", "20280101 20280501",
         "20280131T090000 20280229T090000 20280331T090000 20280430T090000",
         ["DTSTART:20280131T090000Z", "RRULE:FREQ=MONTHLY;BYMONTHDAY=-1"]),
    case("Every 31st", "20260101 20260801", "20260131T090000 20260331T090000 20260531T090000 20260731T090000",
         ["DTSTART:20260131T090000Z", "RRULE:FREQ=MONTHLY"]),
    case("Every 29 February", "20240101 20330101", "20240229 20280229 20320229",
         ["DTSTART;VALUE=DATE:20240229", "RRULE:FREQ=YEARLY"]),
    case("No 29 February in 2100", "20960101 21050101", "20960229 21040229",
         ["DTSTART;VALUE=DATE:20240229", "RRULE:FREQ=YEARLY"]),
    case("Two weeks that begin on Monday", "19970801 19970901", "19970805T090000 19970810T090000 19970819T090000 19970824T090000",
         ["DTSTART:19970805T090000Z", "RRULE:FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO"]),
    case("Two weeks that begin on Sunday", "19970801 19970901", "19970805T090000 19970817T090000 19970819T090000 19970831T090000",
         ["DTSTART:19970805T090000Z", "RRULE:FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU"]),
    case("Week 20 without a weekday", "19970101 20000101", "19970512T090000 19980511T090000 19990517T090000",
         ["DTSTART:19970512T090000Z", "RRULE:FREQ=YEARLY;BYWEEKNO=20"]),
    case("Every Monday and the first Tuesday", "20260601 20260701",
         "20260601 20260602 20260608 20260615 20260622 20260629",
         ["DTSTART;VALUE=DATE:20260601", "RRULE:FREQ=MONTHLY;BYDAY=MO,1TU"]),
    case("Whole days: the end does not belong to it", "20260101 20260201",
         "20260109/20260112 20260116/20260119",
         ["DTSTART;VALUE=DATE:20260109", "DTEND;VALUE=DATE:20260112", "RRULE:FREQ=WEEKLY;COUNT=2"]),
    case("A whole day without an end", "20260101 20260201", "20260109/20260110",
         ["DTSTART;VALUE=DATE:20260109"]),
    case("Whole days that began before these days", "20260110 20260111", "20260101/20260201",
         ["DTSTART;VALUE=DATE:20260101", "DTEND;VALUE=DATE:20260201"]),
    case("The end at exactly the last date", "20260101 20260201", "20260105T080000 20260112T080000",
         [f"DTSTART{BERLIN}20260105T090000", "RRULE:FREQ=WEEKLY;UNTIL=20260112T080000Z"]),
    case("The end a second before it", "20260101 20260201", "20260105T080000",
         [f"DTSTART{BERLIN}20260105T090000", "RRULE:FREQ=WEEKLY;UNTIL=20260112T075959Z"]),
    case("The end in UTC is another day than here", "20260101 20260201",
         "20260105T040000 20260106T040000 20260107T040000",
         ["DTSTART;TZID=America/New_York:20260104T230000", "RRULE:FREQ=DAILY;UNTIL=20260107T040000Z"]),
    case("The end is only a day", "20260101 20260201", "20260105T090000 20260112T090000",
         ["DTSTART:20260105T090000Z", "RRULE:FREQ=WEEKLY;UNTIL=20260112"]),
    case("A rule that never fits", "20260101 20400101", "20260105T090000",
         ["DTSTART:20260105T090000Z", "RRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30"]),
    case("A start that does not fit the rule", "20260101 20260120",
         "20260107T090000 20260112T090000 20260119T090000",
         ["DTSTART:20260107T090000Z", "RRULE:FREQ=WEEKLY;BYDAY=MO"]),
    case("The same with a number of dates", "20260101 20260301",
         "20260107T090000 20260112T090000 20260119T090000",
         ["DTSTART:20260107T090000Z", "RRULE:FREQ=WEEKLY;BYDAY=MO;COUNT=3"]),
    case("A length in hours over a change of the clocks", "20260328 20260331",
         "20260328T210000/20260329T050000 20260329T200000/20260330T040000",
         [f"DTSTART{BERLIN}20260328T220000", "DURATION:PT8H", "RRULE:FREQ=DAILY;COUNT=2"]),
    case("A length of a day over a change of the clocks", "20260327 20260331",
         "20260327T110000/20260328T110000 20260328T110000/20260329T100000",
         [f"DTSTART{BERLIN}20260327T120000", "DURATION:P1D", "RRULE:FREQ=DAILY;COUNT=2"]),
    case("An end in another zone, as for a flight", "20260101 20260201",
         "20260105T120000/20260105T200000",
         [f"DTSTART{BERLIN}20260105T130000", "DTEND;TZID=America/New_York:20260105T150000"]),
    case("A daily event since 1990", "20260105 20260107", "20260105T080000 20260106T080000",
         [f"DTSTART{BERLIN}19900101T090000", "RRULE:FREQ=DAILY"]),
    case("The last of 13,155 dates", "20260105 20260201", "20260105T090000 20260106T090000",
         ["DTSTART:19900101T090000Z", "RRULE:FREQ=DAILY;COUNT=13155"]),
]

PLAIN = "DTSTART:20260101T090000Z"
YEARS = "20260101 20270101"
MONTH = "20260601 20260701"
HOSTILE = [
    case("Every second, a billion times, since 1970", MONTH, "", ["DTSTART:19700101T000000Z", "RRULE:FREQ=SECONDLY;COUNT=1000000000"]),
    case("Every second of every day of a year", MONTH, "", [PLAIN, "RRULE:FREQ=YEARLY;BYDAY=MO,TU,WE,TH,FR,SA,SU;BYHOUR=" + ",".join(map(str, range(24))) + f";BYMINUTE={EVERY};BYSECOND={EVERY}"]),
    case("The last second of these in a year", MONTH, "", [PLAIN, "RRULE:FREQ=YEARLY;BYSETPOS=-1;BYDAY=MO,TU,WE,TH,FR,SA,SU;BYHOUR=" + ",".join(map(str, range(24))) + f";BYMINUTE={EVERY};BYSECOND={EVERY}"]),
    case("The second of one second", MONTH, "", [PLAIN, "RRULE:FREQ=SECONDLY;BYSETPOS=2"]),
    case("Every second of 30 February", MONTH, "", [PLAIN, "RRULE:FREQ=SECONDLY;BYMONTH=2;BYMONTHDAY=30;COUNT=1"]),
    case("Daily since the year 1, 900,000 times", MONTH, "", ["DTSTART:00010101T090000Z", "RRULE:FREQ=DAILY;COUNT=900000"]),
    case("Every 4,294,967,295 years", MONTH, "", [PLAIN, "RRULE:FREQ=YEARLY;INTERVAL=4294967295"]),
    case("50,000 dates left out", YEARS, "", [PLAIN, "RRULE:FREQ=HOURLY", "EXDATE:" + ",".join((dt.datetime(2026, 1, 1) + dt.timedelta(hours=n)).strftime("%Y%m%dT%H%M%SZ") for n in range(50000))]),
    case("50,000 dates added", YEARS, "", [PLAIN, "RDATE:" + ",".join((dt.datetime(2026, 1, 1) + dt.timedelta(minutes=n)).strftime("%Y%m%dT%H%M%SZ") for n in range(50000))]),
    case("30,000 rules", MONTH, "", [PLAIN, *["RRULE:FREQ=YEARLY;COUNT=99"] * 30000]),
    case("A length of 4 billion weeks", MONTH, "", [PLAIN, "DURATION:P4294967295W", "RRULE:FREQ=DAILY"]),
    case("Daily, for 100 years each", MONTH, "", ["DTSTART:19300101T090000Z", "DTEND:20300101T090000Z", "RRULE:FREQ=DAILY"]),
    case("9,000 changed dates", MONTH, "", [PLAIN, "RRULE:FREQ=MINUTELY"], *[[f"RECURRENCE-ID:{(dt.datetime(2026, 6, 1) + dt.timedelta(minutes=n)).strftime('%Y%m%dT%H%M%SZ')}", f"DTSTART:20260601T{n % 24:02}0030Z"] for n in range(9000)]),
    case("A zone that changes every second", MONTH, "", ["DTSTART;TZID=X:20260601T090000", "RRULE:FREQ=DAILY"],
         zones="BEGIN:VTIMEZONE\r\nTZID:X\r\nBEGIN:STANDARD\r\nDTSTART:19700101T000000\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nRRULE:FREQ=SECONDLY\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n"),
    case("100,000 components inside each other", MONTH, "", [PLAIN, *["BEGIN:VALARM"] * 100000]),
    case("A line of 10 MB", MONTH, "", [PLAIN, "SUMMARY:" + "a;b,c:" * 1700000]),
]


def ask(program, cases):
    """The answers, and the most memory in MB."""
    work = subprocess.Popen([sys.argv[1], program], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def tell():
        with work.stdin as out:
            for one in cases:
                print(json.dumps({name: one[name] for name in ("id", "ics", "from", "until")}), file=out)

    threading.Thread(target=tell).start()
    answers = [json.loads(line)[program] for line in work.stdout]
    _, _, usage = os.wait4(work.pid, 0)
    return answers, usage.ru_maxrss // 1024


def show(dates):
    one = lambda time: dt.datetime.fromtimestamp(time, dt.timezone.utc).strftime("%m-%dT%H:%M")
    return " ".join(f"{one(start)}/{one(end)}" for start, end in dates[:6])


def hard():
    print(f"== hard: {len(CASES)} cases")
    answers = {program: ask(program, CASES)[0] for program in PROGRAMS}
    for program in PROGRAMS:
        wrong = []
        for one, answer in zip(CASES, answers[program], strict=True):
            got = [tuple(date) for date in answer["dates"]]
            same = got == one["want"] if one["ends"] else [a for a, _ in got] == [a for a, _ in one["want"]]
            if not same:
                wrong.append(f"    {one['id']}: {show(got) or 'nothing'} {answer['notes']}")
        print(f"{program:8} right {len(CASES) - len(wrong)}, wrong {len(wrong)}", *wrong, sep="\n")


def hostile():
    print("\n== hostile: dates found, time, most memory of the whole program")
    for one in HOSTILE:
        print(one["id"])
        for program in PROGRAMS:
            (answer,), memory = ask(program, [one])
            print(f"    {program:8} {len(answer['dates']):5} dates {answer['time'] / 1000:9.1f} ms {memory:5} MB  {answer['notes']}")


def damaged():
    """Changes some bytes of good calendars. Nothing may panic or hang."""
    rng = random.Random(1)
    cases = []
    for number in range(20000):
        one = rng.choice(CASES)
        text = list(one["ics"])
        for _ in range(rng.randint(1, 6)):
            place = rng.randrange(len(text))
            way = rng.random()
            if way < 0.5:
                text[place] = rng.choice("0123456789;:=,-+/\\\"\r\n TZPé\x00")
            elif way < 0.75:
                del text[place : place + rng.randint(1, 30)]
                text.append("")
            else:
                text[place:place] = text[rng.randrange(len(text)) :][: rng.randint(1, 60)]
        cases.append({**one, "id": str(number), "ics": "".join(text)})
    print(f"\n== damaged: {len(cases)} cases")
    for program in PROGRAMS:
        start = time.time()
        answers, memory = ask(program, cases)
        notes = [answer["notes"] for answer in answers]
        longest = max(answer["time"] for answer in answers)
        print(f"{program:8} panics {notes.count('panic')}, hangs {notes.count('hangs')}, longest {longest / 1000:.1f} ms, {memory} MB, {time.time() - start:.1f} s")


if __name__ == "__main__":
    for part in sys.argv[2:] or ["hard", "hostile", "damaged"]:
        {"hard": hard, "hostile": hostile, "damaged": damaged}[part]()
