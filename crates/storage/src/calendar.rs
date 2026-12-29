//! Calendars from a secret link, and their events as the server sent them (ADR-0034).
use crate::{Error, Reader, Result, Store, account::valid_login};
use rusqlite::{OptionalExtension, params};
use std::collections::BTreeSet;
use zeroize::Zeroizing;

/// Not `Debug`, because it holds the link.
pub struct Calendar {
    /// Identifies it to the user, in any letter case.
    pub name: String,
    /// Whoever has it can read the calendar, so it is treated like a password.
    pub link: Zeroizing<String>,
    /// When all of it was last here, in seconds since 1970.
    pub checked: Option<i64>,
}

/// An event of a download.
pub struct Event {
    pub uid: String,
    /// Differs if anything changed that matters.
    pub mark: i64,
    /// When its last date is over, in seconds since 1970.
    pub ends: Option<i64>,
    pub raw: Vec<u8>,
}

/// A calendar without its link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedCalendar {
    pub id: u64,
    pub name: String,
    pub checked: Option<i64>,
    /// The time zones that it describes itself.
    pub zones: Vec<u8>,
}

/// An event as it was stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredEvent {
    /// A number can be used again for another event.
    pub id: i64,
    pub calendar: u64,
    pub raw: Vec<u8>,
}

impl Calendar {
    /// Whether a profile takes it, unless there is one with this name.
    pub fn is_valid(&self) -> bool {
        let name = !self.name.trim().is_empty() && self.name.len() <= 256;
        name && !self.name.chars().any(char::is_control) && valid_login(&self.link)
    }
}

impl Store {
    /// Returns its id. Conflict if there is one with this name.
    pub fn add_calendar(&mut self, calendar: &Calendar) -> Result<u64> {
        if !calendar.is_valid() {
            return Err(Error::InvalidInput);
        }
        let id: Option<i64> = self
            .db
            .query_row(
                "INSERT INTO calendar(name,link) VALUES(?,?) ON CONFLICT DO NOTHING RETURNING id",
                [&*calendar.name, &**calendar.link],
                |r| r.get(0),
            )
            .optional()?;
        Ok(id.ok_or(Error::Conflict)? as u64)
    }

    /// Every calendar with its id, oldest first.
    pub fn calendars(&self) -> Result<Vec<(u64, Calendar)>> {
        let mut stmt = self
            .db
            .prepare("SELECT id,name,link,checked FROM calendar ORDER BY id")?;
        let calendars = stmt.query_map([], |r| {
            let calendar = Calendar {
                name: r.get(1)?,
                link: Zeroizing::new(r.get(2)?),
                checked: r.get(3)?,
            };
            Ok((r.get::<_, i64>(0)? as u64, calendar))
        })?;
        Ok(calendars.collect::<rusqlite::Result<_>>()?)
    }

    /// Deletes a calendar with its link and its events. False if there is none with this name.
    pub fn remove_calendar(&mut self, name: &str) -> Result<bool> {
        // The next migration has to delete its copy here too, as with an account. The copies until
        // now are older than the first calendar.
        Ok(self
            .db
            .execute("DELETE FROM calendar WHERE name=?", [name])?
            > 0)
    }

    /// Puts a complete download in the place of what was there. Events that are not in it are
    /// deleted, but for those in `spared`, which could not be taken. `now` is in seconds since 1970.
    /// Does nothing if the calendar is gone.
    pub fn replace_events(
        &mut self,
        calendar: u64,
        zones: &[u8],
        events: &[Event],
        spared: &BTreeSet<String>,
        now: i64,
    ) -> Result<()> {
        let id = calendar as i64;
        let tx = self.db.transaction()?;
        let there = tx.execute(
            "UPDATE calendar SET zones=?,checked=? WHERE id=?",
            params![zones, now, id],
        )?;
        if there == 0 {
            return Ok(());
        }
        let mut keep: BTreeSet<&str> = spared.iter().map(String::as_str).collect();
        {
            let mut put = tx.prepare(
                "INSERT INTO event(calendar,uid,mark,ends,raw) VALUES(?,?,?,?,?)
                ON CONFLICT(calendar,uid) DO UPDATE SET mark=excluded.mark,ends=excluded.ends,
                raw=excluded.raw WHERE mark!=excluded.mark OR ends IS NOT excluded.ends",
            )?;
            for Event {
                uid,
                mark,
                ends,
                raw,
            } in events
            {
                put.execute(params![id, uid, mark, ends, raw])?;
                keep.insert(uid);
            }
            let mut list = tx.prepare("SELECT id,uid FROM event WHERE calendar=?")?;
            let mut delete = tx.prepare("DELETE FROM event WHERE id=?")?;
            let mut gone = Vec::new();
            let mut rows = list.query([id])?;
            while let Some(row) = rows.next()? {
                if !keep.contains(row.get_ref(1)?.as_str().map_err(rusqlite::Error::from)?) {
                    gone.push(row.get::<_, i64>(0)?);
                }
            }
            for id in gone {
                delete.execute([id])?;
            }
        }
        Ok(tx.commit()?)
    }

    /// The calendar is the same as at the last download. `now` is in seconds since 1970.
    pub fn still_current(&mut self, calendar: u64, now: i64) -> Result<()> {
        self.db.execute(
            "UPDATE calendar SET checked=? WHERE id=?",
            [now, calendar as i64],
        )?;
        Ok(())
    }
}

impl Reader {
    /// Every calendar, oldest first.
    pub fn calendars(&self) -> Result<Vec<ListedCalendar>> {
        let mut stmt = self
            .db
            .prepare("SELECT id,name,checked,zones FROM calendar ORDER BY id")?;
        let calendars = stmt.query_map([], |r| {
            Ok(ListedCalendar {
                id: r.get::<_, i64>(0)? as u64,
                name: r.get(1)?,
                checked: r.get(2)?,
                zones: r.get(3)?,
            })
        })?;
        Ok(calendars.collect::<rusqlite::Result<_>>()?)
    }

    /// The events that can have a date at this moment or later, in seconds since 1970, and some
    /// that turn out to have none.
    pub fn events(&self, from: i64) -> Result<Vec<StoredEvent>> {
        let mut stmt = self.db.prepare(
            "SELECT id,calendar,raw FROM event WHERE ends>=?1
            UNION ALL SELECT id,calendar,raw FROM event WHERE ends IS NULL",
        )?;
        let events = stmt.query_map([from], stored)?;
        Ok(events.collect::<rusqlite::Result<_>>()?)
    }

    pub fn event(&self, id: i64) -> Result<Option<StoredEvent>> {
        let find = "SELECT id,calendar,raw FROM event WHERE id=?";
        Ok(self.db.query_row(find, [id], stored).optional()?)
    }
}

fn stored(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredEvent> {
    Ok(StoredEvent {
        id: row.get(0)?,
        calendar: row.get::<_, i64>(1)? as u64,
        raw: row.get(2)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASS: &str = "synthetic calendar test";

    fn calendar(name: &str) -> Calendar {
        Calendar {
            name: name.into(),
            link: Zeroizing::new("https://calendar.example.test/secret.ics".into()),
            checked: None,
        }
    }

    fn event(uid: &str, mark: i64, ends: Option<i64>) -> Event {
        Event {
            uid: uid.into(),
            mark,
            ends,
            raw: format!("{uid} {mark}\r\n").into_bytes(),
        }
    }

    #[test]
    fn a_calendar_is_added_and_removed_by_name_and_its_link_is_encrypted() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        Store::create(&dir, PASS).unwrap();
        let (mut store, reader) = Store::unlock_for_reading(&dir, PASS).unwrap();
        assert_eq!(store.add_calendar(&calendar("Work")), Ok(1));
        assert_eq!(store.add_calendar(&calendar("work")), Err(Error::Conflict));
        for bad in ["", " ", "a\nb", &"a".repeat(257)] {
            let added = store.add_calendar(&calendar(bad));
            assert_eq!(added, Err(Error::InvalidInput), "{bad}");
        }
        let empty = Calendar {
            link: Zeroizing::default(),
            ..calendar("Other")
        };
        assert_eq!(store.add_calendar(&empty), Err(Error::InvalidInput));
        store
            .replace_events(1, b"zones", &[event("a", 1, None)], &BTreeSet::new(), 5)
            .unwrap();
        let (id, stored) = store.calendars().unwrap().remove(0);
        assert_eq!((id, &*stored.name, stored.checked), (1, "Work", Some(5)));
        assert_eq!(*stored.link, *calendar("Work").link);
        let listed = &reader.calendars().unwrap()[0];
        assert_eq!(
            (listed.checked, &listed.zones[..]),
            (Some(5), &b"zones"[..])
        );

        assert_eq!(store.remove_calendar("Home"), Ok(false));
        assert_eq!(store.remove_calendar("WORK"), Ok(true));
        assert!(reader.calendars().unwrap().is_empty() && reader.events(0).unwrap().is_empty());
        // What is late reaches nobody.
        let late = [event("a", 1, None)];
        store
            .replace_events(1, b"", &late, &BTreeSet::new(), 6)
            .unwrap();
        assert!(reader.events(0).unwrap().is_empty());
        assert!(store.add_calendar(&calendar("Work")).unwrap() > 1);
        drop(reader);
        drop(store);
        for file in std::fs::read_dir(&dir).unwrap() {
            let bytes = std::fs::read(file.unwrap().path()).unwrap();
            assert!(!bytes.windows(10).any(|part| part == b"secret.ics"));
        }
    }

    #[test]
    fn a_download_replaces_what_changed_and_nothing_else() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        Store::create(&dir, PASS).unwrap();
        let (mut store, reader) = Store::unlock_for_reading(&dir, PASS).unwrap();
        store.add_calendar(&calendar("Work")).unwrap();
        store.add_calendar(&calendar("Home")).unwrap();
        let none = BTreeSet::new();
        let first = [
            event("over", 1, Some(10)),
            event("same", 1, Some(100)),
            event("moved", 1, Some(100)),
            event("gone", 1, None),
            event("large", 1, None),
        ];
        store.replace_events(1, b"", &first, &none, 1).unwrap();
        let other = [event("gone", 7, None)];
        store.replace_events(2, b"", &other, &none, 1).unwrap();
        let shown = |from| {
            let events = reader.events(from).unwrap().into_iter();
            let text = |event: StoredEvent| String::from_utf8(event.raw).unwrap();
            let mut all: Vec<_> = events.map(|one| (one.id, text(one))).collect();
            all.sort_unstable();
            all
        };
        let before = shown(100);
        assert_eq!(before.len(), 5);
        assert_eq!(shown(0).len(), 6);

        // The same bytes but for something that does not matter.
        let mut same = event("same", 1, Some(100));
        same.raw = b"other bytes".to_vec();
        let second = [
            event("over", 1, Some(10)),
            same,
            event("moved", 2, Some(50)),
        ];
        let spared = BTreeSet::from(["large".to_owned()]);
        store.replace_events(1, b"", &second, &spared, 2).unwrap();
        let expected = |(_, text): &&(i64, String)| {
            text.starts_with("same") || text.starts_with("large") || text == "gone 7\r\n"
        };
        let expected: Vec<_> = before.iter().filter(expected).cloned().collect();
        assert_eq!((expected.len(), shown(100)), (3, expected));
        // It keeps its number.
        let moved = before.iter().find(|(_, text)| text == "moved 1\r\n");
        let found = reader.event(moved.unwrap().0).unwrap().unwrap();
        assert_eq!((found.calendar, &found.raw[..]), (1, &b"moved 2\r\n"[..]));
        assert_eq!(reader.event(99), Ok(None));

        // Nothing is written for a calendar that did not change, but for the time.
        let writes = store.writes();
        store.replace_events(1, b"", &second, &spared, 3).unwrap();
        assert_eq!(store.writes(), writes + 1);
        store.still_current(1, 4).unwrap();
        assert_eq!(reader.calendars().unwrap()[0].checked, Some(4));
    }
}
