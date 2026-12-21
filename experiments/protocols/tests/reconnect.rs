use imap_next::{
    Interrupt, Io, State,
    client::{Client, Event, Options},
    imap_types::{
        command::{Command, CommandBody, SelectParameter},
        mailbox::Mailbox,
        response::{Code, Data, Status, StatusKind},
    },
};

// Start at SELECT on an authenticated connection with QRESYNC already enabled.
fn select_from_nine() -> Client {
    let mut options = Options::default();
    options.discard_greeting = true;
    let mut client = Client::new(options);
    client.enqueue_command(Command {
        tag: "A2".try_into().unwrap(),
        body: CommandBody::Select {
            mailbox: Mailbox::Inbox,
            parameters: vec![SelectParameter::QResync {
                uid_validity: 42.try_into().unwrap(),
                mod_sequence_value: 9.try_into().unwrap(),
                known_uids: None,
                seq_match_data: None,
            }],
        },
    });
    assert!(
        matches!(client.next(), Err(Interrupt::Io(Io::Output(bytes)))
        if bytes == b"A2 SELECT INBOX (QRESYNC (42 9))\r\n")
    );
    assert!(matches!(client.next(), Ok(Event::CommandSent { .. })));
    client
}

fn next_code(client: &mut Client) -> Code<'static> {
    let Event::StatusReceived {
        status: Status::Untagged(body),
    } = client.next().unwrap()
    else {
        panic!("expected an untagged status");
    };
    assert_eq!(body.kind, StatusKind::Ok);
    body.code.unwrap()
}

#[test]
fn imap_next_select_interrupted_before_tagged_completion() {
    for disconnect in [true, false] {
        let mut client = select_from_nine();
        client.enqueue_input(b"* OK [UIDVALIDITY 42] epoch\r\n* OK [HIGHESTMODSEQ 12] cursor\r\n* VANISHED (EARLIER) 3\r\n");
        assert!(matches!(next_code(&mut client), Code::UidValidity(n) if n.get() == 42));
        assert!(matches!(next_code(&mut client), Code::HighestModSeq(n) if n.get() == 12));
        assert!(matches!(
            client.next(),
            Ok(Event::DataReceived {
                data: Data::Vanished { earlier: true, .. }
            })
        ));
        assert!(matches!(
            client.next(),
            Err(Interrupt::Io(Io::NeedMoreInput))
        ));
        if disconnect {
            continue;
        }
        client.enqueue_input(b"* 1 FETCH (UID 7 FLAGS (\\Seen) MODSEQ (12))\r\nA2 OK selected\r\n");
        assert!(matches!(
            client.next(),
            Ok(Event::DataReceived {
                data: Data::Fetch { .. }
            })
        ));
        assert!(
            matches!(client.next(), Ok(Event::StatusReceived { status: Status::Tagged(result) })
            if result.tag.as_ref() == "A2" && result.body.kind == StatusKind::Ok)
        );
    }
}

#[test]
fn imap_next_select_exposes_reset_and_missing_modseq() {
    let mut client = select_from_nine();
    client.enqueue_input(b"* OK [UIDVALIDITY 43] reset\r\n* OK [NOMODSEQ] unavailable\r\n");
    assert!(matches!(next_code(&mut client), Code::UidValidity(n) if n.get() == 43));
    assert_eq!(next_code(&mut client), Code::NoModSeq);
}

#[test]
fn imap_next_response_limit_resets_between_fetches() {
    fetch_stream(126);
}

fn fetch_stream(count: u32) {
    let mut options = Options::default();
    options.discard_greeting = true;
    options.max_response_size = 64;
    let mut client = Client::new(options);
    for sequence in 1..=count {
        let uid = sequence * 10000;
        client.enqueue_input(format!("* {sequence} FETCH (UID {uid} FLAGS ())\r\n").as_bytes());
        assert!(matches!(client.next(), Ok(Event::DataReceived {
            data: Data::Fetch { seq, .. }
        }) if seq.get() == sequence));
    }
    client.enqueue_input(b"A3 OK fetched\r\n");
    assert!(
        matches!(client.next(), Ok(Event::StatusReceived { status: Status::Tagged(result) })
        if result.tag.as_ref() == "A3" && result.body.kind == StatusKind::Ok)
    );
}

#[test]
fn imap_next_rejects_oversized_uid_search_before_completion() {
    use imap_next::client::Error;
    let mut options = Options::default();
    options.discard_greeting = true;
    options.max_response_size = 64;
    let mut client = Client::new(options);
    client.enqueue_input(b"* SEARCH 10000 20000 30000 40000 50000 60000 70000 80000 90000 100000\r\nA4 OK searched\r\n");
    assert!(matches!(
        client.next(),
        Err(Interrupt::Error(Error::ResponseTooLong { .. }))
    ));
}

// Synthetic UID FETCH response stream. Only a clean completion can publish the scan.
fn scan(
    lines: impl Iterator<Item = String>,
    visible: &mut std::collections::BTreeMap<u32, bool>,
) -> bool {
    use imap_next::imap_types::{
        fetch::MessageDataItem,
        flag::{Flag, FlagFetch},
    };

    let mut options = Options::default();
    options.discard_greeting = true;
    let mut client = Client::new(options);
    let mut staged = std::collections::BTreeMap::new();
    let mut page = Vec::with_capacity(125);
    for line in lines {
        client.enqueue_input(line.as_bytes());
        match client.next().unwrap() {
            Event::DataReceived {
                data: Data::Fetch { items, .. },
            } => {
                let mut uid = None;
                let mut seen = None;
                for item in items.as_ref() {
                    match item {
                        MessageDataItem::Uid(value) => uid = Some(value.get()),
                        MessageDataItem::Flags(flags) => {
                            seen = Some(flags.contains(&FlagFetch::Flag(Flag::Seen)))
                        }
                        _ => {}
                    }
                }
                let (Some(uid), Some(seen)) = (uid, seen) else {
                    return false;
                };
                page.push((uid, seen));
                if page.len() == 125 {
                    staged.extend(page.drain(..));
                }
            }
            Event::StatusReceived {
                status: Status::Tagged(result),
            } if result.tag.as_ref() == "A5" && result.body.kind == StatusKind::Ok => {
                staged.extend(page);
                *visible = staged;
                return true;
            }
            // A sparse scan cannot resolve an EXPUNGE position without a sequence map.
            _ => return false,
        }
    }
    false
}

#[test]
fn sparse_inventory_survives_churn_and_disconnect() {
    let original = (1..=127)
        .map(|i| (i * 10, false))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut visible = original.clone();
    let first_page = || (1..=125).map(|i| format!("* {i} FETCH (UID {} FLAGS ())\r\n", i * 10));
    let interrupted = first_page().chain(["* 126 FETCH (UID 1260 FLAGS ())\r\n".to_owned()]);
    assert!(!scan(interrupted, &mut visible));
    assert_eq!(visible, original);

    for _ in 0..3 {
        let churn = first_page().chain(
            [
                "* 2 EXPUNGE\r\n",
                "* 2 FETCH (UID 30 FLAGS (\\Seen))\r\n",
                "A5 OK complete\r\n",
            ]
            .map(str::to_owned),
        );
        assert!(!scan(churn, &mut visible));
        assert_eq!(visible, original);
    }
    let stable = (1..=127)
        .filter(|&i| i != 2)
        .enumerate()
        .map(|(index, i)| format!("* {} FETCH (UID {} FLAGS ())\r\n", index + 1, i * 10))
        .chain(
            [
                "* 2 FETCH (FLAGS (\\Seen) UID 30)\r\n",
                "A5 OK complete\r\n",
            ]
            .map(str::to_owned),
        );
    assert!(scan(stable, &mut visible));
    let mut expected = original;
    expected.remove(&20);
    expected.insert(30, true);
    assert_eq!(visible, expected);
}

#[test]
#[ignore = "run each size in a fresh process for RSS measurements"]
fn stream_sparse_fetches() {
    let count: u32 = std::env::var("AETHER_TRIAL_ROWS").unwrap().parse().unwrap();
    assert!(count <= u32::MAX / 10000);
    let start = std::time::Instant::now();
    fetch_stream(count);
    println!("{count} rows in {:?}", start.elapsed());
}
