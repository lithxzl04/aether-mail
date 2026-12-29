//! Calendars from a secret link, for reading only (ADR-0034). Each has a task of its own, apart from
//! all mail. The link is treated like a password: it is in no message, error or status.
use crate::{
    accounts,
    mailbox::Job,
    outbox::since_1970,
    reach::{Fault, INTERNET, Reach},
    reading::Desk,
    secrets,
    session::Event as Wake,
};
use aether_calendar::{
    Found, Point, STEPS, Series, Zones,
    jiff::{Timestamp, tz::TimeZone},
    mark, split,
};
use aether_storage::{Calendar, Error, Event, ListedCalendar, Store, StoredEvent};
use reqwest::{Url, header::HeaderValue};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    task::spawn_blocking,
    time::{sleep, timeout},
};
use tokio_rustls::rustls::ClientConfig;
use zeroize::Zeroizing;

const USAGE: &str = "usage: aetherd calendar list
       aetherd calendar add NAME
       aetherd calendar remove NAME
Pipe the passphrase through stdin. add reads the secret link of the calendar from a second line.
Calendars are downloaded only by aetherd serve --sync.";

/// As much as one answer over JMAP.
const LARGEST: usize = if cfg!(test) { 64 << 10 } else { 4 << 20 };
/// For one download, with all redirects.
const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 120 });
/// Between two downloads. Providers renew these links slowly, some only after hours.
const EVERY: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 30 * 60_000 });
/// After the first failure. It doubles each time, up to `EVERY`.
const AGAIN: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 60_000 });

/// For the dates of all events in one answer or download, see [`STEPS`].
const ALL_STEPS: u32 = 10_000_000;
/// Dates in one answer.
const DATES: usize = 1000;
/// Letters of a title or a place in a list.
const LABEL: usize = 300;
/// Days in one question.
const DAYS: i64 = 366;

/// The link as it is asked for, or `None` if Aether does not go there. `webcal` is another name for
/// the same.
fn link(text: &str) -> Option<Zeroizing<String>> {
    let text = text.trim();
    let rest = ["https://", "webcal://", "webcals://"]
        .iter()
        .find_map(|start| {
            let (own, rest) = text.split_at_checked(start.len())?;
            own.eq_ignore_ascii_case(start).then_some(rest)
        })?;
    let url = Url::parse(&Zeroizing::new(format!("https://{rest}"))).ok()?;
    // A password in it would not be sent.
    let bare = url.username().is_empty() && url.password().is_none();
    let url = INTERNET.check(url).filter(|_| bare)?;
    Some(Zeroizing::new(url.into()))
}

fn failed(error: Error) -> io::Error {
    io::Error::other(match error {
        Error::Conflict => "there already is a calendar with this name",
        Error::InvalidInput => "invalid name or link",
        _ => "calendar not changed, storage failed",
    })
}

/// A calendar as the user names it.
pub fn new(name: &str, typed: &str) -> io::Result<Calendar> {
    let bad = "this is no link that Aether can use. It has to begin with https:// and must not \
        name a port, a number instead of a server, or a password";
    let calendar = Calendar {
        name: name.trim().into(),
        link: link(typed).ok_or_else(|| io::Error::other(bad))?,
        checked: None,
    };
    match calendar.is_valid() {
        true => Ok(calendar),
        false => Err(failed(Error::InvalidInput)),
    }
}

pub fn add(store: &mut Store, calendar: &Calendar) -> io::Result<u64> {
    store.add_calendar(calendar).map_err(failed)
}

pub fn remove(store: &mut Store, name: &str) -> io::Result<()> {
    match store.remove_calendar(name).map_err(failed)? {
        true => Ok(()),
        false => Err(io::Error::other("no calendar with this name")),
    }
}

/// The commands for a locked profile.
pub fn run(profile: &Path, args: &[&str]) -> io::Result<()> {
    match *args {
        ["list"] => {
            let [pass] = secrets()?;
            let store = accounts::open(profile, &pass)?;
            for (id, calendar) in store.calendars().map_err(failed)? {
                println!("{id} {}", calendar.name);
            }
            Ok(())
        }
        ["add", name] => {
            let [pass, link] = secrets()?;
            let calendar = new(name, &link)?;
            let id = add(&mut accounts::open(profile, &pass)?, &calendar)?;
            println!("added calendar {id}, used from the next unlock");
            println!("it is downloaded only while the daemon runs as aetherd serve --sync");
            Ok(())
        }
        ["remove", name] => {
            let [pass] = secrets()?;
            remove(&mut accounts::open(profile, &pass)?, name)
        }
        _ => Err(io::Error::other(USAGE)),
    }
}

/// What the status says about a download that failed.
fn state(fault: Fault) -> &'static str {
    match fault {
        Fault::Unreachable => "unreachable",
        Fault::Untrusted => "untrusted-certificate",
        Fault::Private => "private-address",
        Fault::Refused => "refused",
        Fault::TooLarge => "too-large",
    }
}

/// A download that is ready to be stored.
struct Ready {
    zones: Vec<u8>,
    events: Vec<Event>,
    large: BTreeSet<String>,
}

/// `None` if this is no complete calendar.
fn read(body: &[u8]) -> Option<Ready> {
    let file = split(body)?;
    let zones = Zones::new(&file.zones);
    let mut left = ALL_STEPS;
    let events = file.events.into_iter().map(|(uid, raw)| {
        let mut steps = STEPS.min(left);
        let given = steps;
        let ends = Series::read(&raw, &zones).end(&mut steps);
        left -= given - steps;
        Event {
            uid,
            mark: mark(&raw) as i64,
            ends: ends.map(Timestamp::as_second),
            raw,
        }
    });
    Some(Ready {
        events: events.collect(),
        zones: file.zones,
        large: file.large,
    })
}

/// One calendar that is kept up to date.
pub struct Feed {
    pub id: u64,
    pub calendar: Calendar,
    pub tls: Arc<ClientConfig>,
    pub reach: Reach,
    pub events: mpsc::Sender<Wake>,
    pub desk: Arc<Desk>,
    /// The version that is stored, if the server names it, and what was said about it.
    pub stored: (Option<HeaderValue>, String),
}

impl Feed {
    /// Downloads the calendar again and again. A lock drops this at any point.
    pub async fn follow(mut self) {
        let now = since_1970().as_secs() as i64;
        let age = self.calendar.checked.map(|checked| now - checked);
        // An unlock comes often, and says nothing about the calendar.
        let mut wait = match age {
            Some(age @ 0..) => EVERY.saturating_sub(Duration::from_secs(age as u64)),
            _ => Duration::ZERO,
        };
        let first = if wait.is_zero() {
            "starting"
        } else {
            "current"
        };
        self.desk.tell(self.id, first);
        let mut failures = 0;
        loop {
            sleep(wait).await;
            let state = match self.round().await {
                Ok(()) => {
                    (wait, failures) = (EVERY, 0);
                    &self.stored.1
                }
                Err(state) => {
                    wait = AGAIN.saturating_mul(1 << failures).min(EVERY);
                    failures = (failures + 1).min(16);
                    state
                }
            };
            self.desk.tell(self.id, state);
        }
    }

    async fn round(&mut self) -> Result<(), &'static str> {
        let known = self.stored.0.as_ref();
        let link = &self.calendar.link;
        let loading = self.reach.get(&self.tls, link, LARGEST, known);
        let loaded = timeout(PATIENCE, loading).await;
        let loaded = loaded.unwrap_or(Err(Fault::Unreachable)).map_err(state)?;
        let (id, now) = (self.id, since_1970().as_secs() as i64);
        let Some(answer) = loaded else {
            return self.store(move |store| store.still_current(id, now)).await;
        };
        // Reading a large one would hold up the mail, which shares this thread.
        let ready = spawn_blocking(move || read(&answer.body)).await;
        let ready = ready.ok().flatten().ok_or("no-calendar")?;
        let large = ready.large.len();
        self.store(move |store| {
            let Ready {
                zones,
                events,
                large,
            } = ready;
            store.replace_events(id, &zones, &events, &large, now)
        })
        .await?;
        let state = match large {
            0 => "current".into(),
            large => format!("current,large-{large}"),
        };
        self.stored = (answer.tag, state);
        Ok(())
    }

    async fn store(
        &self,
        step: impl FnOnce(&mut Store) -> aether_storage::Result<()> + Send + 'static,
    ) -> Result<(), &'static str> {
        let (answer, answered) = oneshot::channel();
        let job: Job = Box::new(move |store| {
            let _ = answer.send(step(store));
        });
        // A lock drops the job unanswered.
        let _ = self.events.send(Wake::Store(job)).await;
        let stored = answered.await.is_ok_and(|stored| stored.is_ok());
        stored.then_some(()).ok_or("storage-error")
    }
}

/// The time of a question, or `None` if it makes no sense.
pub fn window(from: Option<i64>, until: Option<i64>) -> Option<(Timestamp, Timestamp)> {
    let (from, until) = (from?, until?);
    let length = until.checked_sub(from)?;
    let fits = (0..=DAYS * 86_400).contains(&length);
    let time = |second| Timestamp::from_second(second).ok();
    time(from).zip(time(until)).filter(|_| fits)
}

/// The calendars with what `state` says about each.
pub fn list(calendars: &[ListedCalendar], state: impl Fn(u64) -> String) -> Vec<Value> {
    let one = |one: &ListedCalendar| json!({"id":one.id,"name":one.name,"checked":one.checked,"state":state(one.id)});
    calendars.iter().map(one).collect()
}

fn date(event: &StoredEvent, series: &Series, found: &Found, home: &TimeZone, cut: usize) -> Value {
    let part = &series.parts[found.part];
    let text = |text: &str| text.chars().take(cut).collect::<String>();
    let second = |point: Point| point.moment(home).as_second();
    json!({"event":event.id,"calendar":event.calendar,"start":second(found.start),
        "end":second(found.end),"whole":matches!(found.start, Point::Day(_)),
        "title":text(&part.title),"place":text(&part.place),"unsure":series.unsure})
}

/// What is asked for in a list.
pub struct Days {
    /// By their start.
    pub dates: Vec<Value>,
    pub more: bool,
    pub lost: usize,
}

/// The dates of these events that overlap the time. `None` once `stop` says so.
pub fn days(
    calendars: &[ListedCalendar],
    events: &[StoredEvent],
    (from, until): (Timestamp, Timestamp),
    home: &TimeZone,
    stop: impl Fn() -> bool,
) -> Option<Days> {
    let zones = calendars.iter().map(|one| (one.id, Zones::new(&one.zones)));
    let zones: BTreeMap<_, _> = zones.collect();
    let (mut all, mut left) = (BTreeMap::new(), ALL_STEPS);
    let (mut more, mut lost) = (false, 0);
    for event in events {
        if stop() {
            return None;
        }
        let Some(zones) = zones.get(&event.calendar) else {
            continue;
        };
        let mut series = Series::read(&event.raw, zones);
        lost += series.lost;
        let mut steps = STEPS.min(left);
        let given = steps;
        let (found, whole) = series.dates(from, until, home, &mut steps);
        left -= given - steps;
        series.unsure |= !whole;
        for one in found {
            let at = (one.start.moment(home), one, event.id);
            // Whatever is too late is not even written down.
            let last = all.last_key_value().map(|(last, _)| *last);
            if all.len() < DATES || last.is_some_and(|last| at < last) {
                all.insert(at, date(event, &series, &one, home, LABEL));
            } else {
                more = true;
            }
            if all.len() > DATES {
                all.pop_last();
                more = true;
            }
        }
    }
    Some(Days {
        dates: all.into_values().collect(),
        more,
        lost,
    })
}

/// The date of an event that starts then, with all that is written there.
pub fn event(
    calendar: &ListedCalendar,
    event: &StoredEvent,
    start: i64,
    home: &TimeZone,
) -> Option<Value> {
    let (from, until) = window(Some(start), start.checked_add(1))?;
    let mut series = Series::read(&event.raw, &Zones::new(&calendar.zones));
    let (found, whole) = series.dates(from, until, home, &mut STEPS.clone());
    series.unsure |= !whole;
    let mut found = found.iter();
    let found = found.find(|one| one.start.moment(home) == from)?;
    let text = &series.parts[found.part].text;
    Some(json!({"date":date(event, &series, found, home, usize::MAX),"text":text}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        session::{
            Closed, LOCK_DEADLINE, Session,
            tests::{PASS, pass, profile},
        },
        tls::tests::{encrypt, trusting},
    };
    use aether_ipc::Mail;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::{Shutdown, TcpListener, TcpStream},
        os::unix::net::UnixListener,
        sync::{Mutex, mpsc as std_mpsc},
        thread,
        time::Instant,
    };

    fn utc(text: &str) -> i64 {
        text.parse::<Timestamp>().unwrap().as_second()
    }

    fn event_of(uid: &str, lines: &str) -> String {
        format!("BEGIN:VEVENT\r\nUID:{uid}\r\n{lines}\r\nEND:VEVENT\r\n")
    }

    fn file(events: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{events}END:VCALENDAR\r\n")
    }

    fn whole(head: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\n{head}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    fn to(place: &str) -> String {
        format!("HTTP/1.1 302 Found\r\nLocation: {place}\r\nContent-Length: 0\r\n\r\n")
    }

    /// Gives everybody the answer that it has at the moment, and tells what it was asked.
    fn server(answer: &Arc<Mutex<String>>) -> (Reach, u16, std_mpsc::Receiver<String>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tell, told) = std_mpsc::channel();
        let answer = answer.clone();
        let serve = move |socket: TcpStream| -> io::Result<()> {
            let mut stream = BufReader::new(encrypt(&socket));
            let mut request = String::new();
            while !request.ends_with("\r\n\r\n") {
                if stream.read_line(&mut request)? == 0 {
                    return Ok(());
                }
            }
            let answer = match request.starts_with("GET /elsewhere ") {
                true => whole("", &file("")),
                false => answer.lock().unwrap().clone(),
            };
            let _ = tell.send(request);
            stream.get_mut().write_all(answer.as_bytes())?;
            stream.get_mut().flush()?;
            socket.shutdown(Shutdown::Write)
        };
        thread::spawn(move || {
            for socket in listener.incoming() {
                // The daemon may hang up on what is too large.
                let _ = serve(socket.unwrap());
            }
        });
        let reach = Reach {
            allowed: |_| true,
            port: Some(port),
        };
        (reach, port, told)
    }

    /// A calendar that is stored with a link to this server, as nobody could add it.
    fn stored(dir: &Path, port: u16) {
        let calendar = Calendar {
            name: "Work".into(),
            link: Zeroizing::new(format!("https://localhost:{port}/secret-link.ics")),
            checked: None,
        };
        Store::unlock(dir, PASS)
            .unwrap()
            .add_calendar(&calendar)
            .unwrap();
    }

    fn open(dir: &Path, tls: Arc<ClientConfig>, reach: Reach) -> Session {
        let connect = move |_, tasks: &mut crate::session::Tasks| {
            tasks.follow(&tls, reach);
            tasks.synthetic(1);
            Ok(())
        };
        Session::unlock(dir.into(), pass(), connect).unwrap()
    }

    fn eventually(session: &Session, state: &str) {
        let until = Instant::now() + Duration::from_secs(20);
        let state = format!(" calendar-1={state}");
        loop {
            let status = session.status().get();
            if status.ends_with(&state) {
                return;
            }
            assert!(!status.contains("secret"), "{status}");
            assert!(Instant::now() < until, "{status}, not {state}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Asks as the window does.
    fn ask(session: &Session) -> Mail {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("mail.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let mail = Mail::open(&path).unwrap();
        let desk = session.desk().unwrap();
        desk.admit(listener.accept().unwrap().0).unwrap();
        mail
    }

    fn titles(session: &Session) -> Vec<String> {
        let year = (utc("2027-01-01T00:00:00Z"), utc("2027-12-31T00:00:00Z"));
        let days = ask(session).days(year.0, year.1).unwrap();
        assert!(!days.more && days.lost == 0);
        days.dates.into_iter().map(|date| date.title).collect()
    }

    #[test]
    fn only_a_link_that_can_be_used_is_taken() {
        for (typed, expected) in [
            (
                " https://a.example.test/b.ics?c=d ",
                Some("https://a.example.test/b.ics?c=d"),
            ),
            (
                "WebCal://a.example.test/b",
                Some("https://a.example.test/b"),
            ),
            (
                "webcals://a.example.test:443/b",
                Some("https://a.example.test/b"),
            ),
            ("http://a.example.test/b", None),
            ("https://a.example.test:8443/b", None),
            ("https://me:pass@a.example.test/b", None),
            ("https://192.0.2.1/b", None),
            ("https://[::1]/b", None),
            ("https://", None),
            ("a.example.test/b", None),
            ("file:///etc/passwd", None),
            ("", None),
        ] {
            assert_eq!(
                link(typed).as_deref().map(String::as_str),
                expected,
                "{typed}"
            );
        }
        let error = new("Work", "http://a.example.test/secret").err().unwrap();
        assert!(!error.to_string().contains("secret"));
        assert!(new(" ", "https://a.example.test/b").is_err());
        assert_eq!(
            new(" Work ", "https://a.example.test/b").unwrap().name,
            "Work"
        );
    }

    #[test]
    fn a_calendar_is_kept_and_nothing_goes_with_a_bad_answer() {
        let (_tmp, dir, _) = profile();
        let one = event_of(
            "1",
            "SUMMARY:One\r\nDTSTART:20270101T090000Z\r\nRRULE:FREQ=MONTHLY;COUNT=2",
        );
        let two = event_of("2", "SUMMARY:Two\r\nDTSTART:20270115T090000Z");
        let answer = Arc::new(Mutex::new(whole(
            "ETag: \"v1\"\r\n",
            &file(&[&*one, &two].concat()),
        )));
        let say = |text: String| *answer.lock().unwrap() = text;
        let (reach, port, told) = server(&answer);
        stored(&dir, port);
        let session = open(&dir, trusting(), reach);
        eventually(&session, "current");
        assert_eq!(titles(&session), ["One", "Two", "One"]);
        // It says little about itself, and nothing but the version that it has.
        let heads = |request: &str| {
            let mut heads: Vec<_> = request
                .lines()
                .filter_map(|line| Some(line.split_once(':')?.0.to_ascii_lowercase()))
                .collect();
            heads.sort_unstable();
            heads.join(" ")
        };
        assert_eq!(heads(&told.recv().unwrap()), "accept host user-agent");
        let second = told.recv().unwrap();
        assert_eq!(heads(&second), "accept host if-none-match user-agent");
        assert!(second.contains("\"v1\""));

        let part = file(&one);
        for (text, state) in [
            (whole("", &part[..part.len() - 9]), "no-calendar"),
            // It was announced to be longer.
            (
                whole("", &part).replace("Content-Length: 1", "Content-Length: 9"),
                "unreachable",
            ),
            (whole("", "<html>Log in</html>"), "no-calendar"),
            (
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".into(),
                "refused",
            ),
            (
                "HTTP/1.1 503 Busy\r\nContent-Length: 0\r\n\r\n".into(),
                "unreachable",
            ),
            (whole("", &"a".repeat(LARGEST + 1)), "too-large"),
            (
                format!("HTTP/1.1 200 OK\r\n\r\n{}", "a".repeat(LARGEST + 1)),
                "too-large",
            ),
            (
                to(&format!("https://127.0.0.1:{port}/elsewhere")),
                "private-address",
            ),
            (to("https://localhost/elsewhere"), "private-address"),
            (to("file:///etc/passwd"), "private-address"),
            (to("/again"), "refused"),
            // The version that it has. It is good again, whatever was said before.
            ("HTTP/1.1 304 Not Modified\r\n\r\n".into(), "current"),
        ] {
            say(text);
            // The third request from now on comes after everything about this answer.
            told.try_iter().for_each(drop);
            for _ in 0..3 {
                let asked = told.recv_timeout(PATIENCE).unwrap();
                assert!(!asked.contains("/elsewhere"), "{state}");
            }
            eventually(&session, state);
            assert_eq!(titles(&session), ["One", "Two", "One"], "{state}");
        }
        assert!(
            told.try_iter()
                .all(|request| !request.contains("/elsewhere"))
        );

        // What is not in a complete answer is gone.
        say(whole("", &file(&two.replace("Two", "New"))));
        let until = Instant::now() + Duration::from_secs(20);
        while titles(&session) != ["New"] {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(10));
        }
        let days = ask(&session).days(0, 0).unwrap();
        let one = &days.calendars[0];
        assert_eq!(
            (&*one.name, &*one.state, days.dates.len()),
            ("Work", "current", 0)
        );
        assert!(one.checked.is_some());
        // An event that is too large keeps its old version, and is counted.
        let large = event_of("2", &format!("SUMMARY:Two\r\nX-A:{}", "a".repeat(1 << 20)));
        let ready = read(file(&large).as_bytes()).unwrap();
        assert_eq!((ready.events.len(), ready.large.len()), (0, 1));
        // To the end of an allowed way.
        say(to(&format!("https://localhost:{port}/elsewhere")));
        while !titles(&session).is_empty() {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn nobody_is_asked_at_home_or_with_a_wrong_certificate() {
        let answer = Arc::new(Mutex::new(whole("", &file(""))));
        let (reach, port, told) = server(&answer);
        let home = Reach {
            allowed: INTERNET.allowed,
            ..reach
        };
        let system = crate::tls::trust().unwrap();
        for (tls, reach, state) in [
            (trusting(), home, "private-address"),
            (system, reach, "untrusted-certificate"),
        ] {
            let (_tmp, dir, _) = profile();
            stored(&dir, port);
            let session = open(&dir, tls, reach);
            eventually(&session, state);
        }
        assert!(told.try_recv().is_err());
    }

    #[test]
    fn a_server_that_hangs_holds_up_neither_mail_nor_a_lock() {
        let (_tmp, dir, _) = profile();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        stored(&dir, port);
        let reach = Reach {
            allowed: |_| true,
            port: Some(port),
        };
        let session = open(&dir, trusting(), reach);
        let (mut peer, _) = listener.accept().unwrap();
        let until = Instant::now() + PATIENCE;
        while !session.status().get().contains("1=synced@1") {
            assert!(Instant::now() < until, "the mail waited");
            thread::sleep(Duration::from_millis(5));
        }
        let start = Instant::now();
        assert!(matches!(session.lock().unwrap(), Closed::Locked));
        assert!(start.elapsed() < LOCK_DEADLINE, "{:?}", start.elapsed());
        peer.set_read_timeout(Some(LOCK_DEADLINE)).unwrap();
        // What it said first is still there, and then the end.
        peer.read_to_end(&mut Vec::new()).unwrap();
        assert!(Store::unlock(&dir, PASS).is_ok());
    }

    fn stored_event(id: i64, lines: &str) -> StoredEvent {
        StoredEvent {
            id,
            calendar: 1,
            raw: event_of("1", lines).into_bytes(),
        }
    }

    fn listed() -> ListedCalendar {
        ListedCalendar {
            id: 1,
            name: "Work".into(),
            checked: None,
            zones: Vec::new(),
        }
    }

    #[test]
    fn a_list_has_the_first_dates_of_all_events_and_an_end() {
        let time = window(
            Some(utc("2027-01-01T00:00:00Z")),
            Some(utc("2027-01-31T00:00:00Z")),
        );
        let time = time.unwrap();
        let days = |events: &[StoredEvent]| {
            super::days(&[listed()], events, time, &TimeZone::UTC, || false).unwrap()
        };
        let found = days(&[
            stored_event(1, "SUMMARY:c\r\nDTSTART:20270103T090000Z"),
            stored_event(
                2,
                "SUMMARY:b\r\nDTSTART;VALUE=DATE:20270102\r\nDTEND;VALUE=DATE:20270104",
            ),
            stored_event(
                3,
                "SUMMARY:a\r\nLOCATION:Raum 5\r\nDTSTART:20261231T230000Z\r\nDURATION:PT2H\r\nRRULE:X=1",
            ),
            stored_event(4, "SUMMARY:lost"),
            StoredEvent {
                calendar: 9,
                ..stored_event(5, "DTSTART:20270103T090000Z")
            },
        ]);
        let expected = json!([
            {"event":3,"calendar":1,"start":utc("2026-12-31T23:00:00Z"),"end":utc("2027-01-01T01:00:00Z"),
                "whole":false,"title":"a","place":"Raum 5","unsure":true},
            {"event":2,"calendar":1,"start":utc("2027-01-02T00:00:00Z"),"end":utc("2027-01-04T00:00:00Z"),
                "whole":true,"title":"b","place":"","unsure":false},
            {"event":1,"calendar":1,"start":utc("2027-01-03T09:00:00Z"),"end":utc("2027-01-03T09:00:00Z"),
                "whole":false,"title":"c","place":"","unsure":false},
        ]);
        assert_eq!(
            (json!(found.dates), found.more, found.lost),
            (expected, false, 1)
        );

        // Many events that never end, and one that comes first and is read last.
        let mut many: Vec<_> = (10..60)
            .map(|id| stored_event(id, "DTSTART:20270105T090000Z\r\nRRULE:FREQ=HOURLY"))
            .collect();
        let long = "\u{1}".repeat(1000);
        many.push(stored_event(
            1,
            &format!("DTSTART:20270101T090000Z\r\nSUMMARY:{long}"),
        ));
        let found = days(&many);
        assert_eq!((found.dates.len(), found.more), (DATES, true));
        assert_eq!(found.dates[0]["title"], "\u{1}".repeat(LABEL));
        // The window takes 8 MiB at most, and JSON writes these with six.
        const { assert!(DATES * (2 * LABEL * 6 + 300) < 8 << 20) };

        let none = super::days(&[listed()], &many, time, &TimeZone::UTC, || true);
        assert!(none.is_none());
        for (from, until) in [
            (5, 4),
            (0, DAYS * 86_400 + 1),
            (i64::MIN, i64::MAX),
            (i64::MAX, i64::MAX),
        ] {
            assert_eq!(window(Some(from), Some(until)), None);
        }
        assert_eq!(window(None, Some(1)), None);
    }

    #[test]
    fn an_event_is_found_by_its_start() {
        let one = stored_event(
            1,
            &format!(
                "SUMMARY:{}\r\nDESCRIPTION:a\\nb\r\nDTSTART:20270101T090000Z\r\nRRULE:FREQ=DAILY",
                "x".repeat(999)
            ),
        );
        let start = utc("2027-03-01T09:00:00Z");
        let found = event(&listed(), &one, start, &TimeZone::UTC).unwrap();
        assert_eq!(
            (&found["text"], &found["date"]["start"]),
            (&json!("a\nb"), &json!(start))
        );
        assert_eq!(found["date"]["title"], "x".repeat(999));
        assert_eq!(event(&listed(), &one, start + 1, &TimeZone::UTC), None);
    }
}
