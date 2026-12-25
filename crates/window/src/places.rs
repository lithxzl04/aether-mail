//! The mailboxes one can choose from, and what the list shows.
use aether_ipc::{ARCHIVE, INBOX, Mailbox, Mailboxes, TRASH};

/// One mailbox, or the inboxes of all accounts.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// `None` for all inboxes.
    pub id: Option<i64>,
    pub name: String,
    /// The address of the account.
    pub account: String,
    /// What it is for, such as `trash`. `None` for all inboxes.
    pub role: Option<String>,
}

impl View {
    pub fn inboxes() -> Self {
        Self {
            id: None,
            name: "All inboxes".into(),
            account: String::new(),
            role: None,
        }
    }

    /// Icons for its line in the list, the best one first.
    pub fn icon(&self) -> &'static str {
        match self.role.as_deref() {
            None if self.id.is_none() => "mail-inbox-symbolic mail-unread-symbolic",
            Some(INBOX) => "mail-inbox-symbolic mail-unread-symbolic",
            Some("drafts") => "document-edit-symbolic",
            Some("sent") => "mail-send-symbolic",
            Some(ARCHIVE) => "mail-archive-symbolic folder-download-symbolic",
            Some("junk") => "mail-mark-junk-symbolic",
            Some(TRASH) => "user-trash-symbolic",
            _ => "folder-symbolic",
        }
    }

    pub fn title(&self) -> String {
        match &*self.account {
            "" => self.name.clone(),
            account => format!("{}, {account}", self.name),
        }
    }
}

/// Roles in the order in which their mailboxes are listed. All others follow by name.
const FIRST: [&str; 6] = [INBOX, "drafts", "sent", ARCHIVE, "junk", TRASH];

/// All inboxes first, and then the mailboxes of each account.
pub fn views(all: Mailboxes) -> Vec<View> {
    let (accounts, mut mailboxes) = (all.accounts, all.mailboxes);
    mailboxes.sort_by_cached_key(|mailbox| {
        let account = accounts.iter().position(|one| one.id == mailbox.account);
        let role = mailbox.role.as_deref();
        let rank = FIRST.iter().position(|first| role == Some(first));
        (
            account.unwrap_or(accounts.len()),
            mailbox.account,
            rank.unwrap_or(FIRST.len()),
            mailbox.name.to_lowercase(),
        )
    });
    let view = |mailbox: Mailbox| {
        let account = accounts.iter().find(|one| one.id == mailbox.account);
        let role = mailbox.role.as_deref();
        View {
            id: Some(mailbox.id),
            role: mailbox.role.clone(),
            // IMAP writes INBOX.
            name: match role {
                Some(INBOX) => "Inbox".into(),
                // Gmail puts its own folders into one that holds nothing else.
                _ => match mailbox.name.strip_prefix("[Gmail]/") {
                    Some(name) => name.to_owned(),
                    None => mailbox.name,
                },
            },
            account: match account {
                Some(account) => account.address.clone(),
                None => format!("account {}", mailbox.account),
            },
        }
    };
    let views = mailboxes.into_iter().map(view);
    std::iter::once(View::inboxes()).chain(views).collect()
}

/// One line at the side.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Mailbox(View),
    /// The address of an account, and whether its mailboxes follow.
    Account(String, bool),
    Drafts,
    Outbox,
}

impl Line {
    /// Whether both stand for the same thing. An account stays the same when it is unfolded.
    pub fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Mailbox(one), Self::Mailbox(other)) => one.id == other.id,
            (Self::Account(one, _), Self::Account(other, _)) => one == other,
            _ => self == other,
        }
    }
}

/// The lines at the side. One account at most is unfolded, and an only one is from the start.
pub fn lines(views: &[View], unfolded: Option<&str>) -> Vec<Line> {
    let mut accounts: Vec<_> = views.iter().map(|view| &*view.account).collect();
    accounts.retain(|account| !account.is_empty());
    accounts.dedup();
    let unfolded = match (unfolded, &accounts[..]) {
        (None, [only]) => Some(*only),
        (chosen, _) => chosen,
    };
    let all = views.iter().filter(|view| view.account.is_empty());
    let mut lines: Vec<_> = all.cloned().map(Line::Mailbox).collect();
    for account in accounts {
        let open = unfolded == Some(account);
        lines.push(Line::Account(account.to_owned(), open));
        let inside = views.iter().filter(|view| open && view.account == account);
        lines.extend(inside.cloned().map(Line::Mailbox));
    }
    lines.extend([Line::Drafts, Line::Outbox]);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_ipc::Account;

    #[test]
    fn mailboxes_are_listed_by_account_and_use() {
        let mailbox = |id, account, name: &str, role: Option<&str>| Mailbox {
            id,
            account,
            name: name.into(),
            role: role.map(str::to_owned),
        };
        let account = |id, address: &str| Account {
            id,
            address: address.into(),
            name: String::new(),
            copies: None,
        };
        let all = Mailboxes {
            revision: 1,
            accounts: vec![account(2, "b@example.test"), account(1, "a@example.test")],
            mailboxes: vec![
                mailbox(1, 1, "INBOX", Some("inbox")),
                mailbox(2, 2, "work", None),
                mailbox(3, 2, "[Gmail]/Papierkorb", Some("trash")),
                mailbox(4, 2, "Bills", None),
                mailbox(5, 2, "Inbox", Some("inbox")),
                // An invented account has no address.
                mailbox(6, 9, "Gesendet", Some("sent")),
            ],
            refused: Default::default(),
        };
        let listed = views(all);
        let titles: Vec<_> = listed.iter().map(View::title).collect();
        assert_eq!(
            titles,
            [
                "All inboxes",
                "Inbox, b@example.test",
                "Papierkorb, b@example.test",
                "Bills, b@example.test",
                "work, b@example.test",
                "Inbox, a@example.test",
                "Gesendet, account 9",
            ]
        );
        let trash: Vec<_> = listed
            .iter()
            .filter(|view| view.role.as_deref() == Some(TRASH))
            .collect();
        assert_eq!((trash.len(), trash[0].id), (1, Some(3)));
    }

    #[test]
    fn one_account_is_unfolded_at_most() {
        let view = |id, account: &str| View {
            id: Some(id),
            name: format!("box {id}"),
            account: account.into(),
            role: None,
        };
        let shown = |views: &[View], unfolded| {
            let lines = lines(views, unfolded).into_iter().map(|line| match line {
                Line::Mailbox(view) => view.name,
                Line::Account(name, open) => format!("{name} {open}"),
                other => format!("{other:?}"),
            });
            lines.collect::<Vec<_>>().join(", ")
        };
        let one = [View::inboxes(), view(1, "a"), view(2, "a")];
        assert_eq!(
            shown(&one, None),
            "All inboxes, a true, box 1, box 2, Drafts, Outbox"
        );
        // Folded by the user.
        assert_eq!(
            shown(&one, Some("")),
            "All inboxes, a false, Drafts, Outbox"
        );
        let two = [View::inboxes(), view(1, "a"), view(2, "a"), view(3, "b")];
        assert_eq!(
            shown(&two, None),
            "All inboxes, a false, b false, Drafts, Outbox"
        );
        assert_eq!(
            shown(&two, Some("b")),
            "All inboxes, a false, b true, box 3, Drafts, Outbox"
        );
        assert_eq!(
            shown(&[View::inboxes()], None),
            "All inboxes, Drafts, Outbox"
        );
        let account = |open| Line::Account("a".into(), open);
        assert!(account(true).is(&account(false)));
        assert!(!account(true).is(&Line::Mailbox(view(1, "a"))));
    }
}
