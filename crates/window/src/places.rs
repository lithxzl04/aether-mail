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
}
