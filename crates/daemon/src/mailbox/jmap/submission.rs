//! JMAP submission. Only content() may issue EmailSubmission/set.
//! A lost delivery reply allows one read-only check while the attempt is still held.
use super::*;
use crate::outbox::{Opened, Transport};
use aether_storage::{Attempt, Reply};

/// Drafts with the same Message-ID that one attempt considers. Each attempt stores at most one.
const MAX_DRAFTS: usize = 64;

pub struct Prepared {
    session: Session,
    request: RequestBuilder,
    submission: Value,
}

fn reply(code: u16) -> Reply {
    Reply {
        code,
        enhanced: None,
    }
}

// The composer supplies a single unfolded Message-ID. Never upload a Bcc header.
pub fn message_id(bytes: &[u8]) -> Option<&str> {
    let header = &bytes[..bytes.len().min(64 << 10)];
    let end = header.windows(4).position(|part| part == b"\r\n\r\n")?;
    let mut found = None;
    let mut previous_id = false;
    for line in std::str::from_utf8(&header[..end]).ok()?.split("\r\n") {
        if line.contains(['\r', '\n', '\0']) {
            return None;
        }
        if line.starts_with([' ', '\t']) {
            if previous_id {
                return None;
            }
            continue;
        }
        let (name, value) = line.split_once(':')?;
        let name = name.trim_end();
        if name.eq_ignore_ascii_case("bcc") || name.eq_ignore_ascii_case("resent-bcc") {
            return None;
        }
        previous_id = name.eq_ignore_ascii_case("message-id");
        if previous_id {
            let value = value.trim();
            let inner = value.strip_prefix('<')?.strip_suffix('>')?;
            if found.is_some()
                || !inner.contains('@')
                || inner.contains(['<', '>'])
                || !inner.bytes().all(|b| b.is_ascii_graphic())
            {
                return None;
            }
            found = Some(value);
        }
    }
    found
}

fn key(value: &Value) -> Result<&str> {
    value.as_str().filter(|s| id(s)).ok_or(Protocol)
}

fn unique<'a>(list: &'a [Value], field: &str, value: &str) -> Result<&'a str> {
    let mut matches = list.iter().filter(|row| row[field] == value);
    let row = matches.next().ok_or(AccessLost)?;
    if matches.next().is_some() {
        return Err(Protocol);
    }
    key(&row["id"])
}

// RFC 8620 §5.3. Only a receipt for this creation id can settle the attempt.
enum Creation<'a> {
    Created(&'a Value),
    Rejected(&'a str),
}

fn creation(response: &Value) -> Result<Creation<'_>> {
    let success = &response["created"];
    let failed = &response["notCreated"];
    let only = |v: &Value| {
        v.as_object()
            .is_some_and(|m| m.len() == 1 && m.contains_key("out"))
    };
    // Stalwart leaves `newState` out of a refused submission, against RFC 8620 §5.3. It is clear.
    let whole = response["newState"].is_string();
    if whole && only(success) && (failed.is_null() || failed == &json!({})) {
        key(&success["out"]["id"])?;
        Ok(Creation::Created(&success["out"]))
    } else if only(failed) && (success.is_null() || success == &json!({})) {
        Ok(Creation::Rejected(string(&failed["out"]["type"])?))
    } else {
        Err(Protocol)
    }
}

impl Session {
    async fn records(&mut self, method: &str, args: Value) -> Result<Vec<Value>> {
        let mut response = self.read(method, args).await?;
        if response["notFound"] != json!([]) || !response["state"].is_string() {
            return Err(Protocol);
        }
        match response["list"].take() {
            Value::Array(rows) if rows.len() <= self.max_get => Ok(rows),
            _ => Err(Protocol),
        }
    }

    /// Every match, or an error if there are more than `limit`.
    async fn search(&mut self, method: &str, filter: Value, limit: usize) -> Result<Vec<String>> {
        let response = self
            .read(
                method,
                json!({"filter":filter,"calculateTotal":true,"limit":limit}),
            )
            .await?;
        let list = ids(&response["ids"], limit)?;
        if response["position"] != 0 || response["total"] != list.len() {
            return Err(Protocol);
        }
        Ok(list.into_iter().map(str::to_owned).collect())
    }

    async fn lookup(&mut self, method: &str, filter: Value) -> Result<Option<String>> {
        Ok(self.search(method, filter, 1).await?.pop())
    }

    async fn draft(
        &mut self,
        header: &str,
        drafts: &str,
        upload: Url,
        bytes: &[u8],
    ) -> Result<String> {
        let request = self.http.post(upload);
        let request = request.header(header::CONTENT_TYPE, "message/rfc822");
        let blob = exchange(self.login.sign(request).body(bytes.to_vec())).await?;
        if blob["accountId"] != self.account
            || blob["size"] != bytes.len()
            || blob["type"] != "message/rfc822"
        {
            return Err(Protocol);
        }
        let blob_id = key(&blob["blobId"])?;
        let query =
            json!({"inMailbox":drafts,"hasKeyword":"$draft","header":["Message-ID",header]});
        let found = self.search("Email/query", query, MAX_DRAFTS).await?;
        if !found.is_empty() {
            // One of them may have been sent already. Its submission could also confirm a later
            // lost request.
            if self
                .lookup("EmailSubmission/query", json!({"emailIds":found}))
                .await?
                .is_some()
            {
                return Err(Protocol);
            }
            // Drafts beyond the server's limit are not compared. That costs one more draft.
            let asked = &found[..found.len().min(self.max_get)];
            let rows = self
                .records(
                    "Email/get",
                    json!({"ids":asked,"properties":["id","blobId","mailboxIds","keywords"]}),
                )
                .await?;
            for row in &rows {
                let email = key(&row["id"])?;
                if !asked.iter().any(|id| id == email) {
                    return Err(Protocol);
                }
                let marks = marks(row)?;
                // Header search can be a substring match, and the user may have edited a draft.
                // Never submit a different message.
                if row["blobId"] == blob_id
                    && marks.mailboxes.contains(drafts)
                    && marks.flags.contains("$draft")
                {
                    return Ok(email.to_owned());
                }
            }
            // A server may give the same bytes another blob id, as Stalwart does (D33). Storing
            // the message again sends nothing. The other drafts stay, as they may be the user's.
        }
        let import = json!({"emails":{"out":{"blobId":blob_id,"mailboxIds":{(drafts):true},"keywords":{"$draft":true}}}});
        let response = self.read("Email/import", import).await?;
        let Creation::Created(row) = creation(&response)? else {
            return Err(Protocol);
        };
        // The stored message can get another blob id than the upload, as at Stalwart (D33). The
        // receipt is for this very import, so the size is enough to notice changed bytes.
        if row["size"] != bytes.len() {
            return Err(Protocol);
        }
        Ok(key(&row["id"])?.to_owned())
    }

    async fn prepare(mut self, attempt: &Attempt, header: &str) -> Result<Option<Prepared>> {
        let (template, limit) = self.upload.as_ref().ok_or(AccessLost)?;
        if !self.writable || !template.contains("{accountId}") {
            return Err(AccessLost);
        }
        if attempt.message.len() as u64 > *limit {
            return Ok(None);
        }
        let expanded = template.replace("{accountId}", &self.account);
        if expanded.contains(['{', '}']) {
            return Err(Protocol);
        }
        let url = endpoint(&self.home, &self.base, &expanded)?;
        let identities = self
            .records("Identity/get", json!({"properties":["id","email"]}))
            .await?;
        let identity = unique(&identities, "email", &attempt.sender)?;
        let boxes = self
            .records("Mailbox/get", json!({"properties":["id","role"]}))
            .await?;
        let drafts = unique(&boxes, "role", "drafts")?;
        let sent = unique(&boxes, "role", "sent")?;
        if drafts == sent {
            return Err(Protocol);
        }
        let email = self.draft(header, drafts, url, &attempt.message).await?;
        let recipients: Vec<_> = attempt
            .recipients
            .iter()
            .map(|address| json!({"email":address}))
            .collect();
        let submission = json!({"identityId":identity,"emailId":email,
            "envelope":{"mailFrom":{"email":attempt.sender},"rcptTo":recipients}});
        let args = json!({"create":{"out":submission},"onSuccessUpdateEmail":{"#out":{
            (format!("mailboxIds/{drafts}")):null,(format!("mailboxIds/{sent}")):true,"keywords/$draft":null,
            "keywords/$seen":true
        }}});
        let request = self.request("EmailSubmission/set", args)?;
        Ok(Some(Prepared {
            session: self,
            request,
            submission,
        }))
    }

    async fn evidence(&mut self, expected: &Value) -> Result<bool> {
        let filter =
            json!({"emailIds":[expected["emailId"]],"identityIds":[expected["identityId"]]});
        let Some(receipt) = self.lookup("EmailSubmission/query", filter).await? else {
            return Ok(false);
        };
        let rows = self
            .records(
                "EmailSubmission/get",
                json!({"ids":[receipt],
            "properties":["id","emailId","identityId","envelope","undoStatus"]}),
            )
            .await?;
        let [row] = rows.as_slice() else {
            return Err(Protocol);
        };
        Ok(row["id"] == receipt
            && row["emailId"] == expected["emailId"]
            && row["identityId"] == expected["identityId"]
            && row["envelope"] == expected["envelope"]
            && row["undoStatus"] == "final")
    }
}

impl Jmap {
    async fn deliver(&mut self, session: &mut Session, request: RequestBuilder) -> Result<Reply> {
        let envelope = exchange(request).await?;
        let (error, result) = session.unpack(envelope, "EmailSubmission/set")?;
        if error {
            // A method error has no receipt for this creation. Honor a rate limit
            // without making a readback request or assuming delivery failed.
            return Err(if result["type"] == "rateLimit" {
                Paused(Some(Duration::ZERO))
            } else {
                Protocol
            });
        }
        match creation(&result)? {
            Creation::Created(_) => Ok(reply(250)),
            Creation::Rejected("rateLimit") => {
                self.failure = Some(Paused(Some(Duration::ZERO)));
                Ok(reply(451))
            }
            Creation::Rejected("overQuota" | "serverUnavailable") => Ok(reply(451)),
            Creation::Rejected(
                "tooLarge" | "forbiddenFrom" | "forbiddenMailFrom" | "forbiddenToSend"
                | "invalidRecipients" | "noRecipients" | "invalidEmail" | "tooManyRecipients"
                | "forbidden" | "invalidProperties",
            ) => Ok(reply(550)),
            Creation::Rejected(_) => Err(Protocol),
        }
    }
}

impl Transport for Jmap {
    type Data = Prepared;

    fn take_failure(&mut self) -> Option<Failure> {
        self.failure.take()
    }

    async fn open(&mut self, attempt: &Attempt) -> Opened<Prepared> {
        let all = |code| {
            attempt
                .recipients
                .iter()
                .map(|a| (a.clone(), reply(code)))
                .collect()
        };
        let Some(header) = message_id(&attempt.message) else {
            return Opened::NotSent(all(550));
        };
        let prepared = async {
            let session = Session::discover(&self.tls, &self.login).await?;
            session.prepare(attempt, header).await
        }
        .await;
        match prepared {
            Ok(Some(prepared)) => Opened::Ready(prepared, all(250)),
            Ok(None) => Opened::NotSent(all(552)),
            Err(LoginRefused) => Opened::LoginRefused,
            Err(error) => {
                self.failure = Some(error);
                Opened::NotSent(vec![])
            }
        }
    }

    async fn content(&mut self, data: Prepared, _: &[u8]) -> Option<Reply> {
        let Prepared {
            mut session,
            request,
            submission,
        } = data;
        match self.deliver(&mut session, request).await {
            Ok(result) => return Some(result),
            Err(failure @ (Paused(_) | LoginRefused | AccessLost)) => {
                self.failure = Some(failure);
                return None;
            }
            Err(_) => {}
        }
        // Do not replay the submission. The durable sending phase survives cancellation
        // during this check as unknown, including a lock or crash after remote acceptance.
        let check = async {
            let mut fresh = Session::discover(&self.tls, &self.login).await?;
            // The same ids would name something else in another account.
            if fresh.account != session.account {
                return Err(AccessLost);
            }
            fresh.evidence(&submission).await
        };
        match tokio::time::timeout(CALL_LIMIT, check).await {
            Ok(Ok(true)) => Some(reply(250)),
            Ok(Err(error)) => {
                self.failure = Some(error);
                None
            }
            _ => None,
        }
    }
}
