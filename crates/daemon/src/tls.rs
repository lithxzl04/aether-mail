//! TLS for the IMAP and JMAP adapters (ADR-0011). lettre builds the same policy for SMTP, and
//! cannot take a finished configuration.
use crate::mailbox::Failure;
use std::{error::Error, io, sync::Arc, time::Duration};
use tokio::{
    net::{TcpStream, lookup_host},
    time::timeout,
};
use tokio_rustls::{
    TlsConnector,
    client::TlsStream,
    rustls::{
        self, ClientConfig, RootCertStore, crypto::aws_lc_rs::default_provider,
        pki_types::ServerName,
    },
};

/// Per resolved address, so an unreachable IPv6 address still leaves time for IPv4.
pub const CONNECT_LIMIT: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 30 });

/// TLS 1.2 and 1.3 with the system's certificate authorities, which are read here. Blocks on
/// files. Without any authority, every connection fails as [`Failure::Untrusted`].
#[cfg_attr(not(test), expect(dead_code, reason = "used by real adapters"))]
pub fn trust() -> Result<Arc<ClientConfig>, rustls::Error> {
    let mut roots = RootCertStore::empty();
    // Skips what cannot be read, like lettre.
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    config(roots)
}

fn config(roots: RootCertStore) -> Result<Arc<ClientConfig>, rustls::Error> {
    let config = ClientConfig::builder_with_provider(Arc::new(default_provider()))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// Connects with TLS from the first byte. Nothing can be sent before the certificate has been
/// checked for `host`.
#[cfg_attr(not(test), expect(dead_code, reason = "used by real adapters"))]
pub async fn connect(
    config: &Arc<ClientConfig>,
    host: &str,
    port: u16,
) -> Result<TlsStream<TcpStream>, Failure> {
    let interrupted = |_| Failure::Interrupted;
    let name = ServerName::try_from(host.to_owned()).map_err(|_| Failure::Interrupted)?;
    let connector = TlsConnector::from(config.clone());
    let mut failure = Failure::Interrupted;
    for address in lookup_host((host, port)).await.map_err(interrupted)? {
        let connecting = async {
            let socket = TcpStream::connect(address).await?;
            connector.connect(name.clone(), socket).await
        };
        match timeout(CONNECT_LIMIT, connecting).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(error)) if untrusted(&error) => failure = Failure::Untrusted,
            Ok(Err(_)) | Err(_) => {}
        }
    }
    Err(failure)
}

/// Whether a connection failed because of the server's certificate.
pub fn untrusted(error: &(dyn Error + 'static)) -> bool {
    use rustls::Error::{InvalidCertificate, NoCertificatesPresented};
    let cause = match error.downcast_ref::<io::Error>() {
        // Its source() skips the error it carries.
        Some(error) => error.get_ref().map(|inner| inner as &(dyn Error + 'static)),
        None => error.source(),
    };
    matches!(
        error.downcast_ref(),
        Some(InvalidCertificate(_) | NoCertificatesPresented)
    ) || cause.is_some_and(untrusted)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use rustls::{
        ServerConfig, ServerConnection, StreamOwned,
        pki_types::{CertificateDer, PrivateKeyDer, UnixTime, pem::PemObject},
        time_provider::TimeProvider,
    };
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream as Socket},
        thread,
        time::Instant,
    };

    /// Synthetic, made for these tests: self-signed for `localhost`, valid until 2126. The key
    /// protects nothing.
    pub const CERTIFICATE: &str = "\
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

    pub trait Stream: Read + Write + Send {}
    impl<T: Read + Write + Send> Stream for T {}

    /// Serves the test certificate.
    pub fn serving() -> Arc<ServerConfig> {
        let certificate = CertificateDer::from_pem_slice(CERTIFICATE.as_bytes()).unwrap();
        let key = PrivateKeyDer::from_pem_slice(KEY.as_bytes()).unwrap();
        let config = ServerConfig::builder_with_provider(Arc::new(default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate], key)
            .unwrap();
        Arc::new(config)
    }

    pub fn encrypt(socket: &Socket) -> Box<dyn Stream> {
        let tls = ServerConnection::new(serving()).unwrap();
        Box::new(StreamOwned::new(tls, socket.try_clone().unwrap()))
    }

    /// Trusts only the test certificate.
    pub fn trusting() -> Arc<ClientConfig> {
        let mut roots = RootCertStore::empty();
        let certificate = CertificateDer::from_pem_slice(CERTIFICATE.as_bytes()).unwrap();
        roots.add(certificate).unwrap();
        config(roots).unwrap()
    }

    /// After the test certificate has expired.
    #[derive(Debug)]
    struct Later;

    impl TimeProvider for Later {
        fn current_time(&self) -> Option<UnixTime> {
            let years = 200 * 365 * 24 * 60 * 60;
            Some(UnixTime::since_unix_epoch(Duration::from_secs(years)))
        }
    }

    #[test]
    fn only_a_trusted_server_gets_a_connection_and_the_reason_is_kept() {
        use Failure::{Interrupted, Untrusted};
        type Server = fn(Socket);
        let tls: Server = |socket| {
            let _ = encrypt(&socket).write_all(b"hello");
        };
        let plaintext: Server = |mut socket| {
            let _ = socket.write_all(b"* OK hello\r\n");
            let _ = socket.read_to_end(&mut Vec::new());
        };
        let silent: Server = |mut socket| {
            let _ = socket.read_to_end(&mut Vec::new());
        };
        let mut expired = ClientConfig::clone(&trusting());
        expired.time_provider = Arc::new(Later);
        let nobody = config(RootCertStore::empty()).unwrap();
        // The certificate names localhost only.
        let cases = [
            ("trusted", trusting(), "localhost", tls, Ok(())),
            ("other name", trusting(), "127.0.0.1", tls, Err(Untrusted)),
            ("no authority", nobody, "localhost", tls, Err(Untrusted)),
            // None of them signed the test certificate.
            (
                "system authorities",
                trust().unwrap(),
                "localhost",
                tls,
                Err(Untrusted),
            ),
            (
                "expired",
                Arc::new(expired),
                "localhost",
                tls,
                Err(Untrusted),
            ),
            (
                "no TLS",
                trusting(),
                "localhost",
                plaintext,
                Err(Interrupted),
            ),
            ("closed", trusting(), "localhost", |_| {}, Err(Interrupted)),
            ("silent", trusting(), "localhost", silent, Err(Interrupted)),
        ];
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime.enable_all().build().unwrap();
        for (name, config, host, server, expected) in cases {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = thread::spawn(move || server(listener.accept().unwrap().0));
            let start = Instant::now();
            let connected = runtime.block_on(connect(&config, host, port));
            assert_eq!(connected.map(drop), expected, "{name}");
            assert!(start.elapsed() < 2 * CONNECT_LIMIT, "{name}");
            server.join().unwrap();
        }
    }
}
