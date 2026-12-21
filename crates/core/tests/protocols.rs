//! Scripted responses after decoding. Each fixture represents one account scope.
use aether_core::{Checkpoint, CheckpointError, Scope};
use std::collections::BTreeSet;

const SCOPE: Scope = Scope { account: 1, id: 7 };

mod imap {
    use super::*;

    enum Reply {
        Uid(u32),
        TaggedOk,
        Disconnect,
    }

    struct Mailbox {
        checkpoint: Checkpoint,
        uid_validity: u32,
        uids: BTreeSet<u32>,
        pending_delete: (u32, u32),
    }

    impl Mailbox {
        // SELECT followed by a complete UID inventory. Only tagged success
        // permits inferring deletions from absence.
        fn scan(
            &mut self,
            request: &Checkpoint,
            validity: u32,
            replies: &[Reply],
        ) -> Result<(), CheckpointError> {
            let base = if validity != self.uid_validity {
                self.checkpoint = self.checkpoint.advance(request, None)?;
                self.uid_validity = validity;
                &self.checkpoint
            } else {
                request
            };
            let next = self.checkpoint.advance(base, Some(validity.to_string()))?;
            let mut found = BTreeSet::new();
            for reply in replies {
                match reply {
                    Reply::Uid(uid) => {
                        found.insert(*uid);
                    }
                    Reply::Disconnect => break,
                    Reply::TaggedOk => {
                        self.uids = found;
                        self.checkpoint = next;
                        break;
                    }
                }
            }
            Ok(())
        }

        fn actionable_delete(&self) -> Option<u32> {
            let (epoch, uid) = self.pending_delete;
            (self.checkpoint.cursor().is_some()
                && epoch == self.uid_validity
                && self.uids.contains(&uid))
            .then_some(uid)
        }
    }

    fn inbox() -> Mailbox {
        let start = Checkpoint::new(SCOPE);
        Mailbox {
            checkpoint: start.advance(&start, Some("42".into())).unwrap(),
            uid_validity: 42,
            uids: BTreeSet::from([3, 7]),
            pending_delete: (42, 7),
        }
    }

    use Reply::*;

    #[test]
    fn incomplete_inventory_cannot_expunge_and_replay_converges() {
        let mut mailbox = inbox();
        let request = mailbox.checkpoint.clone();
        mailbox.scan(&request, 42, &[Uid(7), Disconnect]).unwrap();
        assert_eq!(mailbox.uids, BTreeSet::from([3, 7]));
        let complete = [Uid(7), Uid(7), Uid(9), TaggedOk];
        mailbox.scan(&request, 42, &complete).unwrap();
        assert_eq!(
            mailbox.scan(&request, 42, &complete),
            Err(CheckpointError::StaleResponse)
        );
        assert_eq!(mailbox.uids, BTreeSet::from([7, 9]));
        assert_eq!(mailbox.actionable_delete(), Some(7));
    }

    #[test]
    fn uidvalidity_reset_quarantines_delete_even_when_uid_is_reused() {
        let mut mailbox = inbox();
        let old = mailbox.checkpoint.clone();
        mailbox.scan(&old, 43, &[Uid(7), Disconnect]).unwrap();
        assert_eq!(mailbox.checkpoint.cursor(), None);
        assert_eq!(mailbox.actionable_delete(), None);
        assert_eq!(
            mailbox.scan(&old, 42, &[TaggedOk]),
            Err(CheckpointError::StaleResponse)
        );
        let retry = mailbox.checkpoint.clone();
        mailbox.scan(&retry, 43, &[Uid(7), TaggedOk]).unwrap();
        assert_eq!(mailbox.uids, BTreeSet::from([7]));
        assert_eq!(mailbox.pending_delete, (42, 7));
        assert_eq!(mailbox.actionable_delete(), None);
    }
}

mod jmap {
    use super::*;

    struct Changes {
        old_state: &'static str,
        new_state: &'static str,
        created: &'static [&'static str],
        destroyed: &'static [&'static str],
        has_more_changes: bool,
    }

    struct Emails {
        checkpoint: Checkpoint,
        ids: BTreeSet<&'static str>,
        pending_delete: &'static str,
        complete: bool,
    }

    impl Emails {
        fn changes(&mut self, request: &Checkpoint, page: &Changes) -> Result<(), CheckpointError> {
            if request.cursor() != Some(page.old_state) {
                return Err(CheckpointError::StaleResponse);
            }
            let next = self
                .checkpoint
                .advance(request, Some(page.new_state.into()))?;
            self.ids.extend(page.created);
            for id in page.destroyed {
                self.ids.remove(id);
            }
            self.checkpoint = next;
            self.complete = !page.has_more_changes;
            Ok(())
        }

        fn publish_inventory(
            &mut self,
            request: &Checkpoint,
            state: &str,
            inventory: BTreeSet<&'static str>,
        ) -> Result<(), CheckpointError> {
            self.checkpoint = self.checkpoint.advance(request, Some(state.into()))?;
            self.ids = inventory;
            self.complete = true;
            Ok(())
        }

        fn cannot_calculate_changes(
            &mut self,
            request: &Checkpoint,
        ) -> Result<(), CheckpointError> {
            self.checkpoint = self.checkpoint.advance(request, None)?;
            self.complete = false;
            Ok(())
        }
    }

    fn inbox() -> Emails {
        let start = Checkpoint::new(SCOPE);
        Emails {
            checkpoint: start.advance(&start, Some("s1".into())).unwrap(),
            ids: BTreeSet::from(["A", "B"]),
            pending_delete: "B",
            complete: true,
        }
    }

    const FIRST: Changes = Changes {
        old_state: "s1",
        new_state: "s2",
        created: &["C"],
        destroyed: &["A"],
        has_more_changes: true,
    };

    #[test]
    fn reconnect_resumes_from_last_page_and_rejects_duplicate_or_misordered_changes() {
        let mut emails = inbox();
        let start = emails.checkpoint.clone();
        emails.changes(&start, &FIRST).unwrap();
        assert!(!emails.complete);
        // Connection lost before the next Email/changes response.
        let resume = emails.checkpoint.clone();
        assert_eq!(resume.cursor(), Some("s2"));
        for request in [&start, &resume] {
            assert_eq!(
                emails.changes(request, &FIRST),
                Err(CheckpointError::StaleResponse)
            );
        }
        assert_eq!(emails.ids, BTreeSet::from(["B", "C"]));
        let last = Changes {
            old_state: "s2",
            new_state: "s3",
            created: &["D"],
            destroyed: &["C"],
            has_more_changes: false,
        };
        emails.changes(&resume, &last).unwrap();
        assert!(emails.complete);
        assert_eq!(emails.checkpoint.cursor(), Some("s3"));
        assert_eq!(emails.ids, BTreeSet::from(["B", "D"]));
        assert_eq!(emails.pending_delete, "B");
    }

    #[test]
    fn invalid_state_preserves_visible_inventory_until_rebuild() {
        let mut emails = inbox();
        let old = emails.checkpoint.clone();
        emails.cannot_calculate_changes(&old).unwrap();
        assert_eq!(emails.checkpoint.cursor(), None);
        assert!(!emails.complete);
        assert_eq!(
            emails.changes(&old, &FIRST),
            Err(CheckpointError::StaleResponse)
        );
        assert_eq!(emails.ids, BTreeSet::from(["A", "B"]));
        let reset = emails.checkpoint.clone();
        emails
            .publish_inventory(&reset, "fresh", BTreeSet::from(["B", "E"]))
            .unwrap();
        assert_eq!(
            emails.publish_inventory(&reset, "late", BTreeSet::from(["A"])),
            Err(CheckpointError::StaleResponse)
        );
        assert_eq!(emails.ids, BTreeSet::from(["B", "E"]));
        assert_eq!(emails.checkpoint.cursor(), Some("fresh"));
        assert_eq!(
            emails.cannot_calculate_changes(&old),
            Err(CheckpointError::StaleResponse)
        );
        assert!(emails.complete);
        assert!(emails.ids.contains(emails.pending_delete));
    }
}
