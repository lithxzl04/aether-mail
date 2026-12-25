//! The event source (RFC 8620 §7.3): one request that stays open, over which the server names the
//! new state of the account's mail. Only a hint, see ADR-0027.
use super::{
    DOWNLOAD, Failure, Interrupted, Login, Paused, Protocol, Result, Session, Url, check, endpoint,
    header, send,
};
use crate::mailbox::unless;
use reqwest::{Client, Response};
use serde_json::Value;
use std::{
    pin::Pin,
    time::{Duration, Instant},
};
use tokio::time::timeout_at;

/// How often the server should send a sign of life, in seconds. After two and a half times that
/// the connection counts as dead. What the server says about it is not used, because one was
/// reported to name milliseconds.
const PING: &str = "60";
const SILENCE: Duration = Duration::from_millis(if cfg!(test) { 1000 } else { 150_000 });
/// Longest event. It names a few states.
const EVENT: usize = 64 << 10;

pub(super) struct Events {
    source: Source,
    /// What was read and has no end yet.
    held: Vec<u8>,
    heard: Instant,
}

enum Source {
    /// Kept while others use the login, because a server may answer only with its first event.
    Opening(Pin<Box<dyn Future<Output = Result<Response>> + Send>>),
    Open(Response),
}

/// The address for events about mail, if the login may go there.
pub(super) fn address(home: &Url, base: &Url, value: &Value) -> Option<Url> {
    let gaps = [
        ("{types}", "Email"),
        ("{closeafter}", "no"),
        ("{ping}", PING),
    ];
    let fill = |address: String, (gap, value)| address.replace(gap, value);
    let address = gaps.into_iter().fold(value.as_str()?.to_owned(), fill);
    let whole = !address.contains(['{', '}']);
    endpoint(home, base, &address).ok().filter(|_| whole)
}

impl Events {
    /// Sends nothing before the first `fill`.
    fn open(http: &Client, login: &Login, address: Url) -> Self {
        let request = http
            .get(address)
            .header(header::ACCEPT, "text/event-stream");
        let request = login.sign(request).timeout(DOWNLOAD);
        Self {
            source: Source::Opening(Box::pin(send(request))),
            held: Vec::new(),
            heard: Instant::now(),
        }
    }

    /// Waits for more. Dropping this loses nothing.
    async fn fill(&mut self) -> Result<()> {
        // What came while nobody listened is there at once, also after the limit.
        let limit = (self.heard + SILENCE).into();
        match &mut self.source {
            Source::Opening(answer) => {
                let response = timeout_at(limit, answer).await.map_err(|_| Interrupted)??;
                check(&response)?;
                let headers = response.headers();
                let kind = headers.get(header::CONTENT_TYPE);
                let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
                if !kind.to_ascii_lowercase().starts_with("text/event-stream")
                    || headers.contains_key(header::CONTENT_ENCODING)
                {
                    return Err(Protocol);
                }
                self.source = Source::Open(response);
            }
            Source::Open(response) => {
                let chunk = timeout_at(limit, response.chunk()).await;
                let chunk = chunk.map_err(|_| Interrupted)?.map_err(|_| Interrupted)?;
                self.held.extend_from_slice(&chunk.ok_or(Interrupted)?);
            }
        }
        self.heard = Instant::now();
        Ok(())
    }

    /// Takes the complete events out of what was read. The newest state of the account's mail, if
    /// one of them names it.
    fn take(&mut self, account: &str) -> Result<Option<String>> {
        let mut newest = None;
        // An empty line ends an event.
        let end = |held: &[u8]| {
            let ends =
                |i: &usize| held[*i..].starts_with(b"\n\n") || held[*i..].starts_with(b"\n\r\n");
            (0..held.len()).find(ends)
        };
        while let Some(end) = end(&self.held) {
            let event: Vec<u8> = self.held.drain(..=end).collect();
            // The rest of the empty line is not part of the next event.
            let rest = self
                .held
                .iter()
                .position(|byte| *byte == b'\n')
                .unwrap_or(0);
            self.held.drain(..=rest);
            let event = String::from_utf8_lossy(&event);
            let data = event.lines().filter_map(|line| line.strip_prefix("data:"));
            let data = data.collect::<Vec<_>>().join("\n");
            let change: Value = serde_json::from_str(&data).unwrap_or_default();
            if let Some(state) = change["changed"][account]["Email"].as_str() {
                newest = Some(state.to_owned());
            }
        }
        match self.held.len() > EVENT {
            true => Err(Protocol),
            false => Ok(newest),
        }
    }
}

impl Session {
    /// True once the server names another state than `known`, and false once `stop` ends.
    pub(super) async fn listen(
        &mut self,
        known: Option<&str>,
        mut stop: Pin<&mut (impl Future<Output = ()> + Send)>,
    ) -> Result<bool> {
        while let Some(address) = &self.events {
            let events = self
                .open
                .get_or_insert_with(|| Events::open(&self.http, &self.login, address.clone()));
            let heard = match unless(stop.as_mut(), events.fill()).await {
                None => return Ok(false),
                Some(Ok(())) => events.take(&self.account),
                Some(Err(failure)) => Err(failure),
            };
            match heard {
                Ok(None) => {}
                // A change of our own, or one that the last look has seen.
                Ok(Some(state)) if Some(&*state) == known => {}
                Ok(Some(_)) => return Ok(true),
                Err(failure @ (Interrupted | Paused(_) | Failure::Untrusted)) => {
                    self.open = None;
                    return Err(failure);
                }
                // It has none, or another kind. Mail works without it.
                Err(_) => {
                    self.open = None;
                    self.events = None;
                }
            }
        }
        stop.await;
        Ok(false)
    }
}
