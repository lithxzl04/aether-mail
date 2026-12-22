//! SMTP submission over TLS (ADR-0007 step 3). Drives lettre's connection one command at a
//! time, because its `send` hides which recipients were accepted (D13).
use crate::outbox::{Opened, Replies, Transport};
use aether_storage::{Account, Attempt, Reply, Server, Servers};
use lettre::{
    Address,
    transport::smtp::{
        Error,
        authentication::{Credentials, Mechanism},
        client::{AsyncSmtpConnection, TlsParameters},
        commands::{Data, Ehlo, Mail, Rcpt},
        extension::{ClientId, Extension, MailBodyParameter, MailParameter},
        response::{Response, Severity},
    },
};
use std::{
    error::Error as _,
    pin::pin,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use tokio::time::timeout;
use zeroize::Zeroizing;

/// Per resolved address, so an unreachable IPv6 address still leaves time for IPv4.
const CONNECT_LIMIT: Duration = Duration::from_secs(30);
/// Content is written in blocks of this size.
const BLOCK: usize = 64 << 10;
/// RFC 5321 §4.5.3.2.5: longest wait for one block to be written.
const BLOCK_LIMIT: Duration = Duration::from_secs(3 * 60);
/// RFC 5321 §4.5.3.2.6: longest wait for the final reply. Giving up early risks a duplicate.
const FINAL_LIMIT: Duration = Duration::from_secs(10 * 60);
const QUIT_LIMIT: Duration = Duration::from_secs(5);

/// Both kinds need TLS before anything but EHLO is sent. There is no plaintext mode.
#[derive(Clone, Copy, PartialEq)]
pub enum Security {
    /// TLS from the first byte, usually port 465. Preferred (RFC 8314).
    Implicit,
    /// Usually port 587. The connection fails if the server does not offer STARTTLS.
    StartTls,
}

pub enum Secret {
    /// Sent with AUTH PLAIN.
    Password(Zeroizing<String>),
    /// An OAuth 2.0 access token, sent with XOAUTH2. No SMTP server has one yet, because the
    /// owner of the OAuth registration is undecided (ADR-0008).
    #[cfg_attr(not(test), expect(dead_code))]
    Token(Zeroizing<String>),
}

pub struct Smtp {
    host: String,
    port: u16,
    security: Security,
    user: String,
    secret: Secret,
    tls: TlsParameters,
}

/// A transport for every stored account with an SMTP server. Blocks on files, and opens no
/// connection.
pub fn connect(accounts: Vec<(u64, Account)>) -> aether_storage::Result<Vec<(u64, Smtp)>> {
    let transport = |(id, account): (u64, Account)| {
        let Server {
            host,
            port,
            starttls,
            user,
        } = match account.servers {
            Servers::Smtp(smtp) | Servers::Imap { smtp, .. } => smtp,
            Servers::Jmap(_) => return None,
        };
        let security = match starttls {
            true => Security::StartTls,
            false => Security::Implicit,
        };
        // Storage refuses a token for these accounts.
        let smtp = Smtp::new(host, port, security, user, Secret::Password(account.secret));
        // Only a TLS library without any protocol version fails here. A missing certificate
        // store does not. It makes every connection fail.
        let failed = aether_storage::Error::Io(std::io::ErrorKind::Other);
        Some(smtp.map(|smtp| (id, smtp)).map_err(|_| failed))
    };
    accounts.into_iter().filter_map(transport).collect()
}

impl Smtp {
    /// Trusts the system's certificate authorities, which are read here. Blocks on files.
    pub fn new(
        host: String,
        port: u16,
        security: Security,
        user: String,
        secret: Secret,
    ) -> Result<Self, Error> {
        let tls = TlsParameters::new(host.clone())?;
        Ok(Self {
            host,
            port,
            security,
            user,
            secret,
            tls,
        })
    }

    /// An encrypted connection and the server's reply to EHLO.
    async fn connect(&self) -> Option<(AsyncSmtpConnection, Response)> {
        // An address literal for localhost. The real host name would identify this machine.
        let me = ClientId::default();
        let implicit = (self.security == Security::Implicit).then(|| self.tls.clone());
        let server = (self.host.as_str(), self.port);
        let connecting =
            AsyncSmtpConnection::connect_tokio1(server, Some(CONNECT_LIMIT), &me, implicit, None);
        let mut connection = connecting.await.ok()?;
        if !connection.is_encrypted() {
            // Fails if the server does not offer STARTTLS or sends anything early.
            connection.starttls(self.tls.clone(), &me).await.ok()?;
        }
        // lettre drops the SIZE line of its own EHLO, so ask again.
        let hello = connection.command(Ehlo::new(me)).await.ok()?;
        Some((connection, hello))
    }

    async fn login(&self, connection: &mut AsyncSmtpConnection) -> Login {
        let (mechanism, secret) = match &self.secret {
            Secret::Password(password) => (Mechanism::Plain, password),
            Secret::Token(token) => (Mechanism::Xoauth2, token),
        };
        // lettre does not wipe its copy, so keep it only for this command.
        let credentials = Credentials::new(self.user.clone(), secret.to_string());
        match connection.auth(&[mechanism], &credentials).await {
            Ok(reply) if reply.code().severity == Severity::PositiveCompletion => Login::Done,
            // A client error is a server without this mechanism, or the challenge that carries
            // an XOAUTH2 failure.
            Err(error) if error.is_permanent() || error.is_client() => Login::Refused,
            _ => Login::Failed,
        }
    }
}

enum Login {
    Done,
    Refused,
    /// A temporary failure or a lost connection.
    Failed,
}

impl Transport for Smtp {
    type Data = AsyncSmtpConnection;

    async fn open(&mut self, attempt: &Attempt) -> Opened<AsyncSmtpConnection> {
        let Some((mut connection, hello)) = self.connect().await else {
            return Opened::NotSent(Vec::new());
        };
        let unsent = match self.login(&mut connection).await {
            Login::Done => match envelope(&mut connection, &hello, attempt).await {
                Ok(replies) => return Opened::Ready(connection, replies),
                Err(replies) => Opened::NotSent(replies),
            },
            Login::Refused => Opened::LoginRefused,
            Login::Failed => Opened::NotSent(Vec::new()),
        };
        quit(connection);
        unsent
    }

    async fn content(&mut self, connection: AsyncSmtpConnection, message: &[u8]) -> Option<Reply> {
        deliver(connection, message, BLOCK_LIMIT, FINAL_LIMIT).await
    }
}

/// Says goodbye without making the outcome wait for it.
fn quit(mut connection: AsyncSmtpConnection) {
    tokio::spawn(async move { timeout(QUIT_LIMIT, connection.quit()).await.is_ok() });
}

/// MAIL, RCPT and DATA. `Ok` has every recipient's RCPT reply after a 354. `Err` means no
/// content may be sent, and has the replies that explain why.
async fn envelope(
    connection: &mut AsyncSmtpConnection,
    hello: &Response,
    attempt: &Attempt,
) -> Result<Replies, Replies> {
    let everyone = |reply: Reply| -> Replies {
        let recipients = attempt.recipients.iter();
        recipients.map(|address| (address.clone(), reply)).collect()
    };
    let utf8 = connection
        .server_info()
        .supports_feature(Extension::SmtpUtfEight);
    let eight_bit = connection
        .server_info()
        .supports_feature(Extension::EightBitMime);
    let size = size(hello);
    let length = attempt.message.len();
    let ascii = attempt.message.is_ascii();
    if size.is_some_and(|limit| limit > 0 && length > limit) {
        return Err(everyone(TOO_LARGE));
    }
    if !ascii && !eight_bit {
        return Err(everyone(NEEDS_8BIT));
    }
    if !attempt.sender.is_ascii() && !utf8 {
        return Err(everyone(NEEDS_UTF8));
    }
    let sender = attempt.sender.parse::<Address>();
    let sender = sender.map_err(|_| everyone(BAD_SENDER))?;

    let mut parameters = Vec::new();
    if size.is_some() {
        parameters.push(MailParameter::Size(length));
    }
    if !ascii {
        parameters.push(MailParameter::Body(MailBodyParameter::EightBitMime));
    }
    let mut addresses = attempt.recipients.iter().chain([&attempt.sender]);
    if utf8 && !addresses.all(|address| address.is_ascii()) {
        parameters.push(MailParameter::SmtpUtfEight);
    }
    match reply(
        connection
            .command(Mail::new(Some(sender), parameters))
            .await,
    ) {
        Some(reply) if accepted(reply) => {}
        Some(reply) => return Err(everyone(reply)),
        None => return Err(Vec::new()),
    }

    let mut replies = Replies::new();
    for address in &attempt.recipients {
        let answer = match address.parse::<Address>() {
            Err(_) => BAD_RECIPIENT,
            Ok(_) if !address.is_ascii() && !utf8 => NEEDS_UTF8,
            Ok(to) => match reply(connection.command(Rcpt::new(to, Vec::new())).await) {
                Some(answer) => answer,
                None => return Err(rejections(replies)),
            },
        };
        replies.push((address.clone(), answer));
    }
    if !replies.iter().any(|(_, reply)| accepted(*reply)) {
        return Err(replies);
    }
    match reply(connection.command(Data).await) {
        Some(Reply { code: 354, .. }) => Ok(replies),
        // Speaks for the recipients the server had accepted.
        Some(refused) if refused.code >= 400 => {
            for (_, reply) in replies.iter_mut().filter(|(_, reply)| accepted(*reply)) {
                *reply = refused;
            }
            Err(replies)
        }
        _ => Err(rejections(replies)),
    }
}

/// Replies this client gives itself, with the codes a server would use (RFC 3463, RFC 6531).
/// All are permanent: the same message would fail again on this server.
const TOO_LARGE: Reply = own(552, 3, 4);
const NEEDS_8BIT: Reply = own(554, 6, 3);
const NEEDS_UTF8: Reply = own(553, 6, 7);
const BAD_SENDER: Reply = own(553, 1, 7);
const BAD_RECIPIENT: Reply = own(553, 1, 3);

const fn own(code: u16, subject: u16, detail: u16) -> Reply {
    Reply {
        code,
        enhanced: Some((5, subject, detail)),
    }
}

fn accepted(reply: Reply) -> bool {
    reply.code / 100 == 2
}

fn rejections(mut replies: Replies) -> Replies {
    replies.retain(|(_, reply)| !accepted(*reply));
    replies
}

/// The limit from the server's SIZE line, 0 if it names none. `None` without SIZE (RFC 1870).
fn size(hello: &Response) -> Option<usize> {
    let mut words = hello.message().map(str::split_whitespace);
    let mut limit = words.find_map(|mut line| {
        let keyword = line.next()?;
        keyword.eq_ignore_ascii_case("SIZE").then_some(line)
    })?;
    Some(limit.next().and_then(|n| n.parse().ok()).unwrap_or(0))
}

/// The server's reply, positive or not. `None` if there was none or it was not SMTP. Keeps no
/// text, which can repeat addresses.
fn reply(result: Result<Response, Error>) -> Option<Reply> {
    let (code, text) = match result {
        Ok(reply) => {
            let text = reply.first_line().unwrap_or_default().to_owned();
            (reply.code(), text)
        }
        // The source of a negative reply is its text.
        Err(error) => {
            let text = error.source().map(ToString::to_string);
            (error.status()?, text.unwrap_or_default())
        }
    };
    let code = code.into();
    let enhanced = enhanced(code, &text);
    Some(Reply { code, enhanced })
}

/// The RFC 3463 code at the start of a reply, if its class agrees with the reply code.
fn enhanced(code: u16, text: &str) -> Option<(u8, u16, u16)> {
    let mut parts = text.split_whitespace().next()?.splitn(3, '.');
    let mut part = || parts.next()?.parse::<u16>().ok().filter(|n| *n <= 999);
    let (class, subject, detail) = (part()?, part()?, part()?);
    (class == code / 100).then_some((u8::try_from(class).ok()?, subject, detail))
}

/// Sends the content. `None` if a block or the final reply took too long or was lost.
async fn deliver(
    mut connection: AsyncSmtpConnection,
    message: &[u8],
    block_limit: Duration,
    final_limit: Duration,
) -> Option<Reply> {
    let started = AtomicUsize::new(0);
    let blocks = message.chunks(BLOCK).inspect(|_| {
        started.fetch_add(1, Ordering::Relaxed);
    });
    let count = blocks.len();
    let result = {
        let mut sending = pin!(connection.message_iter(blocks));
        loop {
            let before = started.load(Ordering::Relaxed);
            let limit = if before < count {
                block_limit
            } else {
                final_limit
            };
            match timeout(limit, &mut sending).await {
                Ok(result) => break result,
                Err(_) if started.load(Ordering::Relaxed) > before => {}
                // The server may still be reading content, so only close.
                Err(_) => return None,
            }
        }
    };
    let answer = reply(result)?;
    quit(connection);
    Some(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mailbox::synthetic;
    use crate::session::{
        Closed, Session,
        tests::{PASS, pass, profile},
    };
    use aether_storage::{Outgoing, RecipientState, Store};
    use lettre::transport::smtp::client::{Certificate, CertificateStore};
    use rustls::{
        ServerConfig, ServerConnection, StreamOwned,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    };
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::{TcpListener, TcpStream},
        sync::Arc,
        thread::{self, JoinHandle},
        time::Instant,
    };

    /// Synthetic, made for this test: self-signed for `localhost`, valid until 2126. The key
    /// protects nothing.
    const CERTIFICATE: &str = "\
-----BEGIN CERTIFICATE-----\n\
MIIBrjCCAVSgAwIBAgIUNNDioQIUecJwlyJPu9K/29BxTlYwCgYIKoZIzj0EAwIw\n\
JzElMCMGA1UEAwwcQWV0aGVyIHN5bnRoZXRpYyB0ZXN0IHNlcnZlcjAgFw0yNjEy\n\
MjIwNzMxMDVaGA8yMTI2MTEyODA3MzEwNVowJzElMCMGA1UEAwwcQWV0aGVyIHN5\n\
bnRoZXRpYyB0ZXN0IHNlcnZlcjBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABMp4\n\
ub8zSmByq3mevXyu6eAo+WJ/VSiGHLFPQO6dqbHm3+jHn+MJrn9yme0tG8ev/vSQ\n\
/sklgKmkqFKwPOmG5s+jXDBaMBQGA1UdEQQNMAuCCWxvY2FsaG9zdDAOBgNVHQ8B\n\
Af8EBAMCB4AwEwYDVR0lBAwwCgYIKwYBBQUHAwEwHQYDVR0OBBYEFPZm2xzWv/Sx\n\
meID4G5Nbd1hDZ2gMAoGCCqGSM49BAMCA0gAMEUCIQD9XJ6BfEp/Dq47UBh6VEjW\n\
+fBD1gyKVpZE0kvojPriIwIgRQD1iAusl2lsUUCiuw6rrFEYpd6BeEACZAeiUeRK\n\
VMw=\n\
-----END CERTIFICATE-----\n";
    const KEY: &str = "\
-----BEGIN PRIVATE KEY-----\n\
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgEDtyxF7wVAkt4sha\n\
UqhuNJX9r8F6xnFE3rmJKrcKkJihRANCAATKeLm/M0pgcqt5nr18rungKPlif1Uo\n\
hhyxT0Dunamx5t/ox5/jCa5/cpntLRvHr/70kP7JJYCppKhSsDzphubP\n\
-----END PRIVATE KEY-----\n";

    const MESSAGE: &str = "Subject: synthetic\r\n\r\n.starts with a dot\r\n";
    const EIGHT_BIT: &str = "Subject: synthetic\r\n\r\nna\u{ef}ve\r\n";

    trait Stream: Read + Write + Send {}
    impl<T: Read + Write + Send> Stream for T {}

    /// What the server says. The defaults accept everything over implicit TLS.
    #[derive(Clone, Copy)]
    struct Script {
        implicit: bool,
        extensions: &'static [&'static str],
        starttls: &'static str,
        auth: &'static str,
        mail: &'static str,
        data: &'static str,
        /// Empty to stay silent.
        end: &'static str,
        /// Taken before the first and every 1000th line of content.
        pause: Duration,
    }

    const ACCEPT: Script = Script {
        implicit: true,
        extensions: &["SIZE 1000000", "8BITMIME", "AUTH LOGIN PLAIN XOAUTH2"],
        starttls: "220 go\r\n",
        auth: "235 2.7.0 ok",
        mail: "250 2.1.0 ok",
        data: "354 go",
        end: "250 2.0.0 queued",
        pause: Duration::ZERO,
    };
    const STARTTLS: Script = Script {
        implicit: false,
        extensions: &["STARTTLS", "SIZE", "AUTH PLAIN"],
        ..ACCEPT
    };

    fn encrypt(socket: &TcpStream) -> BufReader<Box<dyn Stream>> {
        let certificate = CertificateDer::from_pem_slice(CERTIFICATE.as_bytes()).unwrap();
        let key = PrivateKeyDer::from_pem_slice(KEY.as_bytes()).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate], key)
            .unwrap();
        let tls = ServerConnection::new(Arc::new(config)).unwrap();
        BufReader::new(Box::new(StreamOwned::new(tls, socket.try_clone().unwrap())))
    }

    /// Serves one connection and returns every line it received, with `tls` where a
    /// handshake was started. Recipients starting with b get 450, c 550 and others 250.
    fn serve(script: Script) -> (u16, JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let thread = thread::spawn(move || {
            let mut log = Vec::new();
            let (socket, _) = listener.accept().unwrap();
            let mut stream: BufReader<Box<dyn Stream>> = if script.implicit {
                log.push("tls".into());
                encrypt(&socket)
            } else {
                BufReader::new(Box::new(socket.try_clone().unwrap()))
            };
            let mut answer = "220 mock.test\r\n".to_owned();
            let mut content = false;
            let mut lines = 0;
            loop {
                let sent = stream.get_mut().write_all(answer.as_bytes());
                let mut line = String::new();
                if sent.is_err() || stream.read_line(&mut line).unwrap_or(0) == 0 {
                    return log;
                }
                let line = line.trim_end().to_owned();
                log.push(line.clone());
                let text = match line.split([' ', ':']).next().unwrap() {
                    _ if content && line != "." => {
                        if lines % 1000 == 0 {
                            thread::sleep(script.pause);
                        }
                        lines += 1;
                        answer.clear();
                        continue;
                    }
                    "." => {
                        content = false;
                        script.end
                    }
                    "EHLO" => {
                        answer = "250-mock.test\r\n".into();
                        for extension in script.extensions {
                            answer += &format!("250-{extension}\r\n");
                        }
                        answer += "250 HELP\r\n";
                        continue;
                    }
                    "STARTTLS" => {
                        let _ = stream.get_mut().write_all(script.starttls.as_bytes());
                        stream = encrypt(&socket);
                        log.push("tls".into());
                        answer.clear();
                        continue;
                    }
                    "AUTH" => script.auth,
                    "MAIL" => script.mail,
                    "RCPT" => match line.as_bytes()["RCPT TO:<".len()] {
                        b'b' => "450 4.2.0 busy",
                        b'c' => "550 5.1.1 no",
                        _ => "250 2.1.5 ok",
                    },
                    "DATA" => {
                        content = script.data.starts_with("354");
                        script.data
                    }
                    _ => "221 bye",
                };
                answer = format!("{text}\r\n");
                if text.is_empty() {
                    answer.clear();
                }
            }
        });
        (port, thread)
    }

    fn password() -> Secret {
        Secret::Password(Zeroizing::new("synthetic password".into()))
    }

    /// Trusts only the test certificate, for `name`.
    fn smtp(port: u16, script: &Script, secret: Secret, name: &str) -> Smtp {
        let root = Certificate::from_pem(CERTIFICATE.as_bytes()).unwrap();
        let tls = TlsParameters::builder(name.into())
            .certificate_store(CertificateStore::None)
            .add_root_certificate(root);
        Smtp {
            host: "127.0.0.1".into(),
            port,
            security: match script.implicit {
                true => Security::Implicit,
                false => Security::StartTls,
            },
            user: "me".into(),
            secret,
            tls: tls.build().unwrap(),
        }
    }

    /// One message, its server, and what the ledger and the server's log must show.
    struct Case {
        name: &'static str,
        script: Script,
        secret: fn() -> Secret,
        tls_name: &'static str,
        sender: &'static str,
        to: &'static [&'static str],
        message: &'static str,
        ledger: &'static [(RecipientState, Option<u16>)],
        /// The first lines of the server's log, or all of it if `complete`.
        log: &'static [&'static str],
        complete: bool,
    }

    const CASE: Case = Case {
        name: "",
        script: ACCEPT,
        secret: password,
        tls_name: "localhost",
        sender: "me@example.test",
        to: &["a@example.test"],
        message: MESSAGE,
        ledger: &[(RecipientState::Accepted, Some(250))],
        log: &[],
        complete: false,
    };

    const HELLO: &str = "EHLO [127.0.0.1]";
    const PLAIN: &str = "AUTH PLAIN AG1lAHN5bnRoZXRpYyBwYXNzd29yZA==";

    #[test]
    fn server_answers_decide_the_ledger_and_what_is_sent() {
        use RecipientState::*;
        let cases = [
            Case {
                name: "implicit TLS with mixed recipients",
                to: &["a@example.test", "b@example.test", "c@example.test"],
                ledger: &[
                    (Accepted, Some(250)),
                    (Deferred, Some(450)),
                    (Refused, Some(550)),
                ],
                log: &[
                    "tls",
                    HELLO,
                    HELLO,
                    PLAIN,
                    "MAIL FROM:<me@example.test> SIZE=42",
                    "RCPT TO:<a@example.test>",
                    "RCPT TO:<b@example.test>",
                    "RCPT TO:<c@example.test>",
                    "DATA",
                    "Subject: synthetic",
                    "",
                    "..starts with a dot",
                    ".",
                    "QUIT",
                ],
                complete: true,
                ..CASE
            },
            Case {
                name: "STARTTLS",
                script: STARTTLS,
                log: &[HELLO, "STARTTLS", "tls", HELLO, HELLO, PLAIN],
                ..CASE
            },
            Case {
                name: "STARTTLS not offered",
                script: Script {
                    extensions: &["AUTH PLAIN"],
                    ..STARTTLS
                },
                ledger: &[(Deferred, None)],
                log: &[HELLO],
                complete: true,
                ..CASE
            },
            Case {
                name: "data injected after the STARTTLS reply",
                script: Script {
                    starttls: "220 go\r\n250 injected\r\n",
                    ..STARTTLS
                },
                ledger: &[(Deferred, None)],
                log: &[HELLO, "STARTTLS", "tls"],
                complete: true,
                ..CASE
            },
            Case {
                name: "certificate for another name",
                tls_name: "other.test",
                ledger: &[(Deferred, None)],
                log: &["tls"],
                complete: true,
                ..CASE
            },
            Case {
                name: "OAuth token",
                secret: || Secret::Token(Zeroizing::new("synthetic token".into())),
                log: &[
                    "tls",
                    HELLO,
                    HELLO,
                    "AUTH XOAUTH2 dXNlcj1tZQFhdXRoPUJlYXJlciBzeW50aGV0aWMgdG9rZW4BAQ==",
                ],
                ..CASE
            },
            Case {
                name: "temporary login failure",
                script: Script {
                    auth: "454 4.7.0 later",
                    ..ACCEPT
                },
                ledger: &[(Deferred, None)],
                log: &["tls", HELLO, HELLO, PLAIN, "QUIT"],
                complete: true,
                ..CASE
            },
            Case {
                name: "larger than the server's limit",
                script: Script {
                    extensions: &["size 41", "AUTH PLAIN"],
                    ..ACCEPT
                },
                ledger: &[(Refused, Some(552))],
                log: &["tls", HELLO, HELLO, PLAIN, "QUIT"],
                complete: true,
                ..CASE
            },
            Case {
                name: "8-bit content",
                message: EIGHT_BIT,
                log: &[
                    "tls",
                    HELLO,
                    HELLO,
                    PLAIN,
                    "MAIL FROM:<me@example.test> SIZE=30 BODY=8BITMIME",
                ],
                ..CASE
            },
            Case {
                name: "8-bit content without 8BITMIME",
                script: Script {
                    extensions: &["AUTH PLAIN"],
                    ..ACCEPT
                },
                message: EIGHT_BIT,
                ledger: &[(Refused, Some(554))],
                log: &["tls", HELLO, HELLO, PLAIN, "QUIT"],
                complete: true,
                ..CASE
            },
            Case {
                name: "recipients this server cannot take",
                script: Script {
                    extensions: &["AUTH PLAIN"],
                    ..ACCEPT
                },
                to: &["a@example.test", "no domain", "\u{fc}@example.test"],
                ledger: &[
                    (Accepted, Some(250)),
                    (Refused, Some(553)),
                    (Refused, Some(553)),
                ],
                log: &[
                    "tls",
                    HELLO,
                    HELLO,
                    PLAIN,
                    "MAIL FROM:<me@example.test>",
                    "RCPT TO:<a@example.test>",
                    "DATA",
                ],
                ..CASE
            },
            Case {
                name: "international address",
                script: Script {
                    extensions: &["SMTPUTF8", "AUTH PLAIN"],
                    ..ACCEPT
                },
                to: &["\u{fc}@example.test"],
                log: &[
                    "tls",
                    HELLO,
                    HELLO,
                    PLAIN,
                    "MAIL FROM:<me@example.test> SMTPUTF8",
                    "RCPT TO:<\u{fc}@example.test>",
                ],
                ..CASE
            },
            Case {
                name: "refused sender",
                script: Script {
                    mail: "550 5.7.1 not yours",
                    ..ACCEPT
                },
                to: &["a@example.test", "b@example.test"],
                ledger: &[(Refused, Some(550)), (Refused, Some(550))],
                ..CASE
            },
            Case {
                name: "sender that is not an address",
                sender: "me",
                ledger: &[(Refused, Some(553))],
                log: &["tls", HELLO, HELLO, PLAIN, "QUIT"],
                complete: true,
                ..CASE
            },
            Case {
                name: "DATA refused for now",
                script: Script {
                    data: "451 4.3.0 later",
                    ..ACCEPT
                },
                to: &["a@example.test", "c@example.test"],
                ledger: &[(Deferred, Some(451)), (Refused, Some(550))],
                ..CASE
            },
            Case {
                name: "content refused",
                script: Script {
                    end: "554 5.6.0 no",
                    ..ACCEPT
                },
                ledger: &[(Refused, Some(554))],
                ..CASE
            },
        ];
        let (_tmp, dir, _) = profile();
        let mut store = Store::unlock(&dir, PASS).unwrap();
        let mut queue = |account, id, case: &Case| {
            let out = Outgoing {
                id: [id; 16],
                sender: case.sender,
                recipients: case.to,
                message: case.message.as_bytes(),
            };
            store.queue(account, &out, 0).unwrap();
        };
        let mut transports = Vec::new();
        let mut servers = Vec::new();
        for (account, case) in (1..).zip(&cases) {
            queue(account, 1, case);
            let (port, server) = serve(case.script);
            let smtp = smtp(port, &case.script, (case.secret)(), case.tls_name);
            transports.push((account, smtp));
            servers.push(server);
        }
        // The system's authorities did not sign the test certificate.
        queue(100, 1, &CASE);
        let (port, server) = serve(ACCEPT);
        let host = "localhost".to_owned();
        let untrusting = Smtp::new(host, port, Security::Implicit, "me".into(), password());
        transports.push((100, untrusting.unwrap()));
        drop(store);

        let session =
            Session::unlock(dir.clone(), pass(), synthetic(), |_| Ok(transports)).unwrap();
        thread::sleep(Duration::from_secs(2));
        assert!(!session.status().get().contains("outbox"));
        assert!(matches!(session.lock().unwrap(), Closed::Locked));

        let store = Store::unlock(&dir, PASS).unwrap();
        let ledger = |account| -> Vec<_> {
            let recipients = store.outbox(account).unwrap().remove(0).recipients;
            recipients.iter().map(|r| (r.state, r.code)).collect()
        };
        for ((account, case), server) in (1..).zip(&cases).zip(servers) {
            assert_eq!(ledger(account), case.ledger, "{}", case.name);
            let log = server.join().unwrap();
            let shown = if case.complete {
                log.len()
            } else {
                case.log.len()
            };
            assert_eq!(log[..shown], *case.log, "{}", case.name);
        }
        assert_eq!(ledger(100), [(Deferred, None)]);
        assert_eq!(server.join().unwrap(), ["tls"]);
    }

    #[test]
    fn refused_login_pauses_the_account_until_the_next_unlock() {
        let refused = Script {
            auth: "535 5.7.8 no",
            ..ACCEPT
        };
        // Google answers a bad token with a challenge that carries the error.
        let challenge = Script {
            auth: "334 eyJzdGF0dXMiOiI0MDEifQ==",
            ..ACCEPT
        };
        let no_mechanism = Script {
            extensions: &["AUTH LOGIN"],
            ..ACCEPT
        };
        let (_tmp, dir, _) = profile();
        let mut store = Store::unlock(&dir, PASS).unwrap();
        let mut transports = Vec::new();
        let mut servers = Vec::new();
        for (account, script) in (1..).zip([refused, challenge, no_mechanism]) {
            for id in [1, 2] {
                let out = Outgoing {
                    id: [id; 16],
                    sender: CASE.sender,
                    recipients: CASE.to,
                    message: MESSAGE.as_bytes(),
                };
                store.queue(account, &out, 0).unwrap();
            }
            let (port, server) = serve(script);
            let secret = match account {
                2 => Secret::Token(Zeroizing::new("expired".into())),
                _ => password(),
            };
            transports.push((account, smtp(port, &script, secret, "localhost")));
            servers.push(server);
        }
        drop(store);
        let session =
            Session::unlock(dir.clone(), pass(), synthetic(), |_| Ok(transports)).unwrap();
        thread::sleep(Duration::from_millis(1500));
        let problems = "outbox=1:login-refused,2:login-refused,3:login-refused";
        assert!(session.status().get().ends_with(problems));
        assert!(matches!(session.lock().unwrap(), Closed::Locked));
        let store = Store::unlock(&dir, PASS).unwrap();
        for (account, server) in (1..).zip(servers) {
            let outbox = store.outbox(account).unwrap();
            let tried = outbox.iter().map(|s| s.recipients[0].attempts);
            assert_eq!(tried.collect::<Vec<_>>(), [1, 0], "account {account}");
            assert_eq!(outbox[0].recipients[0].state, RecipientState::Deferred);
            let log = server.join().unwrap();
            assert!(!log.iter().any(|line| line.starts_with("MAIL")), "{log:?}");
        }
    }

    #[test]
    fn stored_accounts_become_transports() {
        let server = |host: &str, starttls| Server {
            host: host.into(),
            port: 2525,
            starttls,
            user: "me".into(),
        };
        let account = |servers| Account {
            address: "me@example.test".into(),
            secret: Zeroizing::new("synthetic password".into()),
            token: false,
            servers,
        };
        let smtp = Servers::Smtp(server("smtp.example.test", false));
        let imap = Servers::Imap {
            imap: server("imap.example.test", false),
            smtp: server("smtp.example.test", true),
        };
        let jmap = Servers::Jmap(server("jmap.example.test", false));
        // JMAP sends through its own connection.
        let accounts = vec![(3, account(smtp)), (4, account(imap)), (5, account(jmap))];
        let transports = connect(accounts).unwrap();
        let expected = [(3, Security::Implicit), (4, Security::StartTls)];
        for ((id, smtp), (account, security)) in transports.iter().zip(expected) {
            assert!(*id == account && smtp.security == security);
            assert_eq!(
                (&*smtp.host, smtp.port, &*smtp.user),
                ("smtp.example.test", 2525, "me")
            );
            let Secret::Password(password) = &smtp.secret else {
                panic!("not a password");
            };
            assert_eq!(password.as_str(), "synthetic password");
        }
        assert_eq!(transports.len(), 2);
    }

    /// The real limits are minutes, so this calls `deliver` with short ones.
    #[test]
    fn content_gives_up_only_when_the_server_stops() {
        let silent = Script { end: "", ..ACCEPT };
        let paused = |millis| Script {
            pause: Duration::from_millis(millis),
            ..ACCEPT
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        // More than the socket buffers hold, so a server that stops reading is noticed.
        let large = ("x".repeat(998) + "\r\n").repeat(17_000);
        let ms = Duration::from_millis;
        for (script, message, block, last, at_least, answered) in [
            (silent, MESSAGE, ms(500), ms(1500), ms(1500), false),
            (paused(3000), &*large, ms(500), ms(20_000), ms(500), false),
            // Slower than the limit for one block, but never stopped.
            (paused(100), &*large, ms(1000), ms(20_000), ms(1000), true),
        ] {
            let (port, server) = serve(script);
            let (elapsed, reply) = runtime.block_on(async {
                let smtp = smtp(port, &script, password(), "localhost");
                let (mut connection, _) = smtp.connect().await.unwrap();
                assert!(connection.command(Data).await.unwrap().has_code(354));
                let start = Instant::now();
                let reply = deliver(connection, message.as_bytes(), block, last).await;
                let elapsed = start.elapsed();
                // Lets the goodbye out.
                tokio::time::sleep(Duration::from_millis(100)).await;
                (elapsed, reply)
            });
            println!("{} bytes, {reply:?} after {elapsed:?}", message.len());
            assert_eq!(reply.is_some(), answered);
            assert!(elapsed >= at_least && elapsed < ms(20_000), "{elapsed:?}");
            let log = server.join().unwrap();
            // QUIT while the content is open would become part of it.
            assert_eq!(log.contains(&"QUIT".to_owned()), answered);
        }
    }

    #[test]
    fn replies_keep_codes_and_no_text() {
        let parse = |text: &str| reply(text.parse::<Response>());
        let ok = |code, enhanced| Some(Reply { code, enhanced });
        assert_eq!(
            parse("250 2.1.5 a@example.test\r\n"),
            ok(250, Some((2, 1, 5)))
        );
        assert_eq!(parse("250 ok\r\n"), ok(250, None));
        assert_eq!(parse("250 5.1.1 class differs\r\n"), ok(250, None));
        assert_eq!(parse("250 2.1234.5 too long\r\n"), ok(250, None));
        assert_eq!(parse("nonsense\r\n"), None);
        let hello = |text: &str| size(&text.parse().unwrap());
        assert_eq!(hello("250-mock.test\r\n250 SIZE 7\r\n"), Some(7));
        assert_eq!(hello("250-mock.test\r\n250 SIZE\r\n"), Some(0));
        assert_eq!(hello("250-mock.test\r\n250 HELP\r\n"), None);
    }
}
