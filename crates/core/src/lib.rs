//! Provider-independent sync checkpoint transitions.
#![forbid(unsafe_code)]

/// A local scope ID identifies a folder, query or object type within one account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    pub account: u64,
    pub id: u64,
}

/// A local revision guards against late responses even when a cursor repeats.
#[derive(Clone, PartialEq, Eq)]
pub struct Checkpoint {
    scope: Scope,
    revision: u64,
    cursor: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointError {
    StaleResponse,
    RevisionExhausted,
}

impl Checkpoint {
    pub fn new(scope: Scope) -> Self {
        Self {
            scope,
            revision: 0,
            cursor: None,
        }
    }

    /// Restore a trusted local snapshot, never a revision supplied by a provider.
    pub fn restore(scope: Scope, revision: u64, cursor: Option<String>) -> Self {
        Self {
            scope,
            revision,
            cursor,
        }
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn cursor(&self) -> Option<&str> {
        self.cursor.as_deref()
    }

    /// Compare the current checkpoint with the snapshot taken before fetching.
    /// Commit the result and page effects together in the same transaction.
    /// A reset uses None and invalidates all outstanding requests for this scope.
    pub fn advance(
        &self,
        requested_at: &Self,
        cursor: Option<String>,
    ) -> Result<Self, CheckpointError> {
        if self != requested_at {
            return Err(CheckpointError::StaleResponse);
        }
        Ok(Self {
            scope: self.scope,
            revision: self
                .revision
                .checked_add(1)
                .ok_or(CheckpointError::RevisionExhausted)?,
            cursor,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revision_cannot_wrap_to_an_earlier_snapshot() {
        let mut current = Checkpoint::new(Scope { account: 1, id: 1 });
        current.revision = u64::MAX;
        assert_eq!(
            current.advance(&current, None).err(),
            Some(CheckpointError::RevisionExhausted)
        );
    }
}
