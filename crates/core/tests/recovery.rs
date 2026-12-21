use aether_core::{Checkpoint, CheckpointError, Scope};
use std::collections::BTreeSet;

const INBOX: Scope = Scope { account: 1, id: 7 };

#[test]
fn late_page_cannot_cross_account_or_folder() {
    let inbox = Checkpoint::new(INBOX);
    for scope in [
        Scope {
            account: 2,
            ..INBOX
        },
        Scope { id: 8, ..INBOX },
    ] {
        let other = Checkpoint::new(scope);
        assert_eq!(
            inbox.advance(&other, Some("next".into())).err(),
            Some(CheckpointError::StaleResponse)
        );
    }
}

#[test]
fn reset_invalidates_old_requests_even_if_cursor_repeats() {
    let initial = Checkpoint::new(INBOX);
    let loaded = initial.advance(&initial, Some("s1".into())).unwrap();
    let reset = loaded.advance(&loaded, None).unwrap();
    assert_eq!(reset.cursor(), None);
    assert!(reset.advance(&initial, Some("old".into())).is_err());
    let rebuilt = reset.advance(&reset, Some("s1".into())).unwrap();
    assert!(rebuilt.advance(&loaded, Some("late".into())).is_err());
}

// Model an atomic store by publishing only a complete replacement snapshot.
#[derive(Clone)]
struct Snapshot {
    checkpoint: Checkpoint,
    remote: BTreeSet<u64>,
    pending_delete: u64,
}

impl Snapshot {
    fn page(&self, request: &Checkpoint, ids: &[u64]) -> Result<Self, CheckpointError> {
        let checkpoint = self.checkpoint.advance(request, Some("s2".into()))?;
        let mut next = Self {
            checkpoint,
            ..self.clone()
        };
        next.remote.extend(ids);
        Ok(next)
    }
}

#[test]
fn replay_before_and_after_commit_preserves_pending_delete() {
    let mut store = Snapshot {
        checkpoint: Checkpoint::new(INBOX),
        remote: BTreeSet::from([1]),
        pending_delete: 1,
    };
    let request = store.checkpoint.clone();
    let ids = [1, 2, 2];
    drop(store.page(&request, &ids).unwrap());
    assert_eq!(store.checkpoint.cursor(), None);
    assert_eq!(store.remote, BTreeSet::from([1]));

    store = store.page(&request, &ids).unwrap();
    assert!(store.page(&request, &ids).is_err());
    assert_eq!(store.checkpoint.cursor(), Some("s2"));
    assert_eq!(store.remote, BTreeSet::from([1, 2]));

    store.checkpoint = store.checkpoint.advance(&store.checkpoint, None).unwrap();
    store.remote.clear();
    store = store.page(&store.checkpoint, &[1, 3]).unwrap();
    assert_eq!(store.pending_delete, 1);
    assert_eq!(store.remote, BTreeSet::from([1, 3]));
}
