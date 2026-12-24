//! The text of messages, which is fetched after the list (ADR-0022). It belongs to the ID of a
//! message and not to its row, so a scan that replaces the row does not lose it.
use crate::{Error, Result, Store};
use aether_core::Scope;
use rusqlite::{OptionalExtension, params};
use std::time::Duration;

/// How many seconds the HTML of a message is kept after it arrived or was opened.
const KEEP_HTML: i64 = 90 * 24 * 60 * 60;

/// What was read from a message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text {
    pub body: String,
    pub html: Option<String>,
    /// The text is longer than what was fetched.
    pub cut: bool,
    pub attachments: Vec<Attachment>,
    pub origin: Origin,
}

/// What a reply needs of the message that it answers. The addresses are lines as one would type
/// them, and everything in it comes from a stranger.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    /// Its Message-ID, or empty.
    pub id: String,
    /// The IDs of the conversation before it, separated by spaces.
    pub references: String,
    /// Where a reply goes.
    pub author: String,
    pub to: String,
    pub cc: String,
}

/// Something in a message that is only fetched when the user asks for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    /// Its media type, such as `image/png`.
    pub kind: String,
    /// `None` if the message was cut off inside it. Then more of them may follow.
    pub size: Option<u64>,
}

pub(crate) const TEXTLESS: &str = "SELECT m.remote_id FROM scope s JOIN message m
    ON m.account=s.account AND m.scope=s.id
    WHERE s.account=? AND s.id=? AND s.cursor IS NOT NULL AND m.fetched=0
    AND m.born<=s.visible AND +m.seen>=s.visible ORDER BY m.received DESC,m.local_id DESC LIMIT ?";
pub(crate) const EXPIRED: &str = "DELETE FROM content_html WHERE content IN (
    SELECT content FROM content_html WHERE expires<=unixepoch() LIMIT ?)";

impl Store {
    /// Up to `limit` messages whose text was not fetched yet, newest first. None while a full
    /// scan runs, because the list comes first.
    pub fn textless(&self, scope: Scope, limit: usize) -> Result<Vec<String>> {
        let limit = i64::try_from(limit).map_err(|_| Error::InvalidInput)?;
        let mut stmt = self.db.prepare(TEXTLESS)?;
        let key = params![scope.account.to_be_bytes(), scope.id.to_be_bytes(), limit];
        let ids = stmt.query_map(key, |r| r.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    /// The folder of a message whose text was not fetched yet or is cut off, whose HTML is not
    /// kept any more, or that was fetched without its [`Origin`]. `None` if there is nothing more to fetch.
    pub fn lacking(&self, scope: Scope, id: &str) -> Result<Option<String>> {
        let folder = self.db.query_row(
            "SELECT s.remote FROM scope s JOIN message m ON m.account=s.account AND m.scope=s.id
            LEFT JOIN content c ON c.account=m.account AND c.scope=m.scope
            AND c.remote_id=m.remote_id
            WHERE s.account=? AND s.id=? AND m.remote_id=? AND (m.fetched=0 OR c.cut=1
                OR c.html=1 AND NOT EXISTS(SELECT 1 FROM content_html WHERE content=c.id)
                OR c.body IS NOT NULL AND NOT EXISTS(SELECT 1 FROM origin WHERE content=c.id))
            AND m.born<=s.visible AND +m.seen>=s.visible",
            params![scope.account.to_be_bytes(), scope.id.to_be_bytes(), id],
            |r| r.get(0),
        );
        Ok(folder.optional()?.flatten())
    }

    /// Keeps the text of a message in place of an earlier one. `None` says that it cannot be
    /// read, so that nobody tries again, and leaves an earlier text alone. HTML that is too old
    /// is left out, unless the user `opened` the message. Returns false if the message is gone.
    pub fn keep_text(
        &mut self,
        scope: Scope,
        id: &str,
        text: Option<&Text>,
        now: Duration,
        opened: bool,
    ) -> Result<bool> {
        let now = i64::try_from(now.as_secs()).map_err(|_| Error::InvalidInput)?;
        let (account, folder) = (scope.account.to_be_bytes(), scope.id.to_be_bytes());
        let tx = self.db.transaction()?;
        let found: Option<(String, i64)> = tx
            .query_row(
                "SELECT sender||char(10)||subject,received FROM message m
                JOIN scope s ON s.account=m.account AND s.id=m.scope
                WHERE m.account=? AND m.scope=? AND m.remote_id=?
                AND m.born<=s.visible AND +m.seen>=s.visible",
                params![account, folder, id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((head, received)) = found else {
            return Ok(false);
        };
        if text.is_some() {
            tx.execute(
                "DELETE FROM content WHERE account=? AND scope=? AND remote_id=?",
                params![account, folder, id],
            )?;
        }
        let html = text.and_then(|text| text.html.as_ref());
        let row: Option<i64> = tx
            .query_row(
                "INSERT INTO content(account,scope,remote_id,head,body,html,cut)
                VALUES(?,?,?,?,?,?,?) ON CONFLICT DO NOTHING RETURNING id",
                params![
                    account,
                    folder,
                    id,
                    head,
                    text.map(|text| &text.body),
                    html.is_some(),
                    text.is_some_and(|text| text.cut)
                ],
                |r| r.get(0),
            )
            .optional()?;
        // A server that dates mail into the future does not keep it longer.
        let since = if opened { now } else { received.min(now) };
        let expires = since.saturating_add(KEEP_HTML);
        if let Some(html) = html
            && expires > now
        {
            tx.execute(
                "INSERT INTO content_html VALUES(?,?,?)",
                params![row, expires, html],
            )?;
        }
        if let Some(Text { origin, .. }) = text {
            tx.execute(
                "INSERT INTO origin VALUES(?,?,?,?,?,?)",
                params![
                    row,
                    origin.id,
                    origin.references,
                    origin.author,
                    origin.to,
                    origin.cc
                ],
            )?;
        }
        let attachments = text.map_or(&[][..], |text| &text.attachments);
        for (ordinal, Attachment { name, kind, size }) in attachments.iter().enumerate() {
            let size = size.map_or(Ok(-1), i64::try_from);
            let size = size.map_err(|_| Error::InvalidInput)?;
            tx.execute(
                "INSERT INTO attachment VALUES(?,?,?,?,?)",
                params![row, ordinal as i64, name, kind, size],
            )?;
        }
        tx.execute(
            "UPDATE message SET fetched=1 WHERE account=? AND scope=? AND remote_id=? AND fetched=0",
            params![account, folder, id],
        )?;
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Change, Envelope, Marks, Page};
    use aether_core::Checkpoint;
    use std::time::{SystemTime, UNIX_EPOCH};

    const PASS: &str = "synthetic content test";
    const DAY: i64 = 24 * 60 * 60;

    fn text(body: &str) -> Text {
        Text {
            body: body.into(),
            html: Some(format!("<p>{body}")),
            cut: false,
            attachments: vec![Attachment {
                name: "a.png".into(),
                kind: "image/png".into(),
                size: Some(9),
            }],
            origin: Origin {
                id: format!("{body}@example.test"),
                author: "Zoë <z@example.test>".into(),
                ..Origin::default()
            },
        }
    }

    /// Lists messages with these IDs and times. Their flags differ from page to page.
    fn list(store: &mut Store, scope: Scope, page: Page, ids: &[(&str, i64)]) -> Checkpoint {
        let base = store.checkpoint(scope).unwrap();
        let marks = Marks {
            flags: [format!("r{}", base.revision())].into(),
            ..Marks::default()
        };
        let envelopes: Vec<_> = ids
            .iter()
            .map(|(id, received)| Envelope {
                sender: "Zoë".into(),
                subject: format!("about {id}"),
                received: *received,
            })
            .collect();
        let changes: Vec<_> = ids
            .iter()
            .zip(&envelopes)
            .map(|((id, _), envelope)| Change::Put {
                id,
                body: "listed",
                envelope,
                marks: &marks,
            })
            .collect();
        store.apply(&base, page, &changes).unwrap()
    }

    fn count(store: &Store, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        store.db.query_row(&sql, [], |r| r.get(0)).unwrap()
    }

    fn open() -> (tempfile::TempDir, Store, Scope, Duration) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("profile");
        Store::create(&dir, PASS).unwrap();
        let mut store = Store::unlock(&dir, PASS).unwrap();
        let scope = store.bind(1, "INBOX").unwrap();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        (tmp, store, scope, now)
    }

    #[test]
    fn a_text_is_fetched_once_and_outlives_a_scan() {
        let (_tmp, mut store, scope, now) = open();
        let other = store.bind(1, "Archive").unwrap();
        list(&mut store, scope, Page::More("p".into()), &[("a", 1)]);
        // The list comes first.
        assert!(store.textless(scope, 9).unwrap().is_empty());
        assert_eq!(
            store.keep_text(scope, "a", Some(&text("early")), now, false),
            Ok(false)
        );
        let all = [("a", 1), ("b", 3), ("c", 2), ("d", 3)];
        list(&mut store, scope, Page::Complete("s".into()), &all);
        list(&mut store, other, Page::Complete("s".into()), &[("b", 9)]);
        assert_eq!(store.textless(scope, 9).unwrap(), ["d", "b", "c", "a"]);
        assert_eq!(store.textless(scope, 2).unwrap(), ["d", "b"]);

        for id in ["b", "d"] {
            let kept = store.keep_text(scope, id, Some(&text("walrus")), now, true);
            assert_eq!(kept, Ok(true));
        }
        // One that cannot be read is not tried again.
        assert_eq!(store.keep_text(scope, "c", None, now, false), Ok(true));
        // More of a message can only be fetched if it is new or was cut off.
        let cut = Text {
            cut: true,
            ..text("walrus")
        };
        for (id, folder) in [("a", Some("INBOX")), ("b", None), ("c", None), ("zz", None)] {
            assert_eq!(store.lacking(scope, id).unwrap().as_deref(), folder, "{id}");
        }
        assert_eq!(store.keep_text(scope, "b", Some(&cut), now, true), Ok(true));
        assert_eq!(store.lacking(scope, "b").unwrap().unwrap(), "INBOX");
        assert_eq!(store.textless(scope, 9).unwrap(), ["a"]);
        assert_eq!(store.textless(other, 9).unwrap(), ["b"]);
        assert_eq!(
            store.keep_text(scope, "zz", Some(&text("walrus")), now, false),
            Ok(false)
        );

        // Words of sender, subject and text are found together, and those of the list still are.
        let find = |store: &Store, words: &str| {
            let mut found = store.search(scope, words).unwrap();
            found.sort();
            found
        };
        assert_eq!(find(&store, "walrus"), ["b", "d"]);
        assert_eq!(find(&store, "zoe walrus about b"), ["b"]);
        assert_eq!(find(&store, "listed"), ["a", "b", "c", "d"]);
        assert!(store.search(other, "walrus").unwrap().is_empty());

        // A delta and a scan send the message again, each with other flags.
        list(&mut store, scope, Page::Delta("t".into()), &[("b", 3)]);
        assert_eq!(find(&store, "walrus"), ["b", "d"]);
        let base = store.checkpoint(scope).unwrap();
        store.apply(&base, Page::Reset, &[]).unwrap();
        assert!(store.textless(scope, 9).unwrap().is_empty());
        list(&mut store, scope, Page::Complete("u".into()), &all[..3]);
        assert_eq!(find(&store, "walrus"), ["b"]);
        while store.clean(1).unwrap() {}
        assert_eq!(find(&store, "walrus"), ["b"]);
        assert_eq!(store.textless(scope, 9).unwrap(), ["a"]);
        // What belonged to the message that is gone went with it.
        assert_eq!(count(&store, "content"), 2);
        assert_eq!(count(&store, "content_html"), 1);
        assert_eq!(count(&store, "attachment"), 1);
        assert_eq!(count(&store, "origin"), 1);
        store.rebuild_search().unwrap();
        assert_eq!(find(&store, "walrus"), ["b"]);
        store
            .db
            .execute_batch(
                "INSERT INTO search_text(search_text,rank) VALUES('integrity-check',1);
                PRAGMA foreign_key_check;",
            )
            .unwrap();
    }

    #[test]
    fn a_new_text_replaces_the_old_one_but_a_failure_does_not() {
        let (_tmp, mut store, scope, now) = open();
        list(&mut store, scope, Page::Complete("s".into()), &[("a", 1)]);
        let short = Text {
            cut: true,
            ..text("first")
        };
        for (text, opened) in [
            (Some(&short), false),
            (Some(&text("second")), true),
            (None, true),
        ] {
            assert_eq!(store.keep_text(scope, "a", text, now, opened), Ok(true));
        }
        assert!(store.search(scope, "first").unwrap().is_empty());
        assert_eq!(store.search(scope, "second").unwrap(), ["a"]);
        let row = store.db.query_row(
            "SELECT c.body,c.html,c.cut,h.body,name,kind,size FROM content c
            JOIN content_html h ON h.content=id JOIN attachment t ON t.content=id",
            [],
            |r| {
                let texts: [String; 4] = [r.get(0)?, r.get(3)?, r.get(4)?, r.get(5)?];
                Ok((texts, r.get(1)?, r.get(2)?, r.get(6)?))
            },
        );
        let texts = ["second", "<p>second", "a.png", "image/png"].map(str::to_owned);
        assert_eq!(row, Ok((texts, 1, 0, 9)));

        // Nothing stays of a text that cannot be stored.
        let mut huge = text("third");
        huge.attachments[0].size = Some(u64::MAX);
        let refused = store.keep_text(scope, "a", Some(&huge), now, false);
        assert_eq!(refused, Err(Error::InvalidInput));
        assert_eq!(store.search(scope, "second").unwrap(), ["a"]);
    }

    #[test]
    fn html_goes_after_90_days_and_comes_back_when_opened() {
        let (_tmp, mut store, reader, _) = crate::flag::tests::open();
        let scope = store.bind(1, "INBOX").unwrap();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let today = now.as_secs() as i64;
        let mail = [
            ("new", today - 89 * DAY),
            ("old", today - 90 * DAY),
            ("future", today + 1000 * DAY),
        ];
        list(&mut store, scope, Page::Complete("s".into()), &mail);
        let html = |store: &Store| -> Vec<(String, i64)> {
            let mut stmt = store
                .db
                .prepare(
                    "SELECT remote_id,expires FROM content JOIN content_html ON content=id
                    ORDER BY remote_id",
                )
                .unwrap();
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            rows.collect::<rusqlite::Result<_>>().unwrap()
        };
        for (id, _) in mail {
            store
                .keep_text(scope, id, Some(&text(id)), now, false)
                .unwrap();
        }
        let first = [
            ("future".into(), today + 90 * DAY),
            ("new".into(), today + DAY),
        ];
        assert_eq!(html(&store), first);
        let shown = |id: &str| {
            let n = store.db.query_row(
                "SELECT local_id FROM message WHERE remote_id=?",
                [id],
                |r| r.get(0),
            );
            let n = n.unwrap();
            (
                reader.text(n).unwrap().unwrap().html,
                reader.html(n).unwrap(),
            )
        };
        assert_eq!(shown("new"), (true, Some("<p>new".into())));
        assert_eq!(shown("old"), (true, None));
        assert_eq!(reader.html(999).unwrap(), None);
        // It has an HTML version, though that is not kept.
        assert_eq!(count(&store, "content WHERE html=1"), 3);
        assert_eq!(store.lacking(scope, "old").unwrap().unwrap(), "INBOX");
        assert_eq!(store.lacking(scope, "new").unwrap(), None);
        store
            .keep_text(scope, "old", Some(&text("old")), now, true)
            .unwrap();
        assert_eq!(html(&store)[2], ("old".into(), today + 90 * DAY));
        assert_eq!(store.lacking(scope, "old").unwrap(), None);

        // Opened 90 days ago.
        let then = now - Duration::from_secs(90 * DAY as u64);
        for id in ["new", "old"] {
            store
                .keep_text(scope, id, Some(&text(id)), then, true)
                .unwrap();
        }
        assert!(store.clean(1).unwrap());
        assert_eq!(html(&store).len(), 2);
        while store.clean(1).unwrap() {}
        assert_eq!(html(&store), first[..1]);
        assert_eq!(store.search(scope, "old").unwrap(), ["old"]);
    }
}
