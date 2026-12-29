//! The mailboxes one can choose from, and what the list shows.
use aether_ipc::{ARCHIVE, INBOX, Mailbox, Mailboxes, TRASH};

/// One mailbox, or the inboxes of all accounts.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// `None` for all inboxes.
    pub id: Option<i64>,
    pub name: String,
    pub owner: Option<u64>,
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
            owner: None,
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
            owner: Some(mailbox.account),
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
    Account {
        id: u64,
        address: String,
        number: usize,
    },
    More(bool),
    Drafts,
    Outbox,
    Calendar,
}

impl Line {
    pub fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Mailbox(one), Self::Mailbox(other)) => one.id == other.id,
            (Self::Account { id: a, .. }, Self::Account { id: b, .. }) => a == b,
            (Self::More(_), Self::More(_)) => true,
            _ => self == other,
        }
    }
}

/// Keep the account targets in place when switching folders.
pub fn lines(views: &[View], chosen: Option<u64>, expanded: bool) -> Vec<Line> {
    let mut lines = vec![Line::Mailbox(View::inboxes())];
    let mut folders = None;
    let mut last = None;
    for view in views {
        let Some(id) = view.owner else { continue };
        if last == Some(id) {
            continue;
        }
        last = Some(id);
        if folders.is_none() || chosen == Some(id) {
            folders = Some(id)
        }
        lines.push(Line::Account {
            id,
            address: view.account.clone(),
            number: lines.len(),
        });
    }
    let inside = views
        .iter()
        .filter(|v| v.id.is_some() && v.owner == folders);
    let mut extra = Vec::new();
    for view in inside {
        if matches!(view.role.as_deref(), Some(INBOX | "sent" | ARCHIVE | TRASH)) {
            lines.push(Line::Mailbox(view.clone()));
        } else {
            extra.push(view);
        }
    }
    if !extra.is_empty() {
        lines.push(Line::More(expanded));
        if expanded {
            lines.extend(extra.into_iter().cloned().map(Line::Mailbox));
        }
    }
    lines.extend([Line::Drafts, Line::Outbox, Line::Calendar]);
    lines
}

pub fn inbox(views: &[View], owner: u64) -> Option<View> {
    views
        .iter()
        .find(|v| v.owner == Some(owner) && v.role.as_deref() == Some(INBOX))
        .cloned()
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
    fn switching_accounts_keeps_targets_fixed_and_scopes_folders_by_id() {
        let view = |id, owner, role: &str| View {
            id: Some(id),
            owner: Some(owner),
            account: "same@example.test".into(),
            name: role.into(),
            role: Some(role.into()),
        };
        let views = [
            View::inboxes(),
            view(5, 9, INBOX),
            view(7, 9, TRASH),
            view(11, 2, INBOX),
            view(12, 3, ARCHIVE),
        ];
        let first = lines(&views, None, false);
        let second = lines(&views, Some(2), false);
        assert_eq!(first[..4], second[..4]);
        assert_eq!(first[4], Line::Mailbox(views[1].clone()));
        assert_eq!(
            second[4..],
            [
                Line::Mailbox(views[3].clone()),
                Line::Drafts,
                Line::Outbox,
                Line::Calendar
            ]
        );
        assert_eq!(inbox(&views, 2), Some(views[3].clone()));
        assert_eq!(inbox(&views, 3), None);
        assert_eq!(lines(&views, Some(404), false), first);
        assert_eq!(lines(&[], None, false).len(), 4);
        let other = [view(6, 1, "drafts"), view(8, 1, INBOX)];
        assert_eq!(lines(&other, None, false)[3], Line::More(false));
        assert_eq!(
            lines(&other, None, true)[4],
            Line::Mailbox(other[0].clone())
        );
    }
}
