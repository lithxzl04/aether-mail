//! HTTPS requests to addresses that somebody else wrote: the pictures of a mail (ADR-0033) and the
//! links of calendars (ADR-0034). Only the public internet is asked, after each lookup of a name and
//! each redirect, and nobody gets a cookie.
use crate::tls;
use reqwest::{
    Client, StatusCode, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    header::{self, HeaderValue},
    redirect, retry,
};
use std::{
    error::Error,
    fmt,
    net::{IpAddr, Ipv4Addr, SocketAddr},
};
use tokio::net::lookup_host;
use tokio_rustls::rustls::ClientConfig;

const REDIRECTS: usize = 5;
/// Says as little as possible. Some servers refuse a request without it.
const PROGRAM: &str = "Mozilla/5.0";

/// Why there is no answer. Never names the address, because a link can be a secret.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fault {
    /// Worth another try.
    Unreachable,
    Untrusted,
    /// The address, or one that it leads to, is not on the public internet.
    Private,
    /// The server has nothing for this address.
    Refused,
    TooLarge,
}

#[derive(Debug, PartialEq)]
pub struct Answer {
    pub body: Vec<u8>,
    /// Names this version of it.
    pub tag: Option<HeaderValue>,
}

/// No address of a name may be asked.
#[derive(Debug)]
struct Private;

impl fmt::Display for Private {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no public address")
    }
}

impl Error for Private {}

/// Whether an address belongs to the public internet. All others are at home, on this computer or
/// in a private network, and nobody else's address may lead there.
fn public(address: IpAddr) -> bool {
    let v4 = |address: Ipv4Addr| {
        let [a, b, c, _] = address.octets();
        !(address.is_private()
            || address.is_loopback()
            || address.is_link_local()
            || address.is_documentation()
            || a == 0
            // Shared by providers, and used by Tailscale.
            || (a == 100 && b & 0xc0 == 64)
            || (a, b, c) == (192, 0, 0)
            || (a == 198 && b & 0xfe == 18)
            || a >= 224)
    };
    match address.to_canonical() {
        IpAddr::V4(address) => v4(address),
        // shortcut: a network that has only IPv6 and translates to IPv4 gets nothing from servers
        // with only IPv4. Allow 64:ff9b::/96 once somebody has such a network.
        IpAddr::V6(address) => {
            let [a, b, ..] = address.segments();
            let tunnel = a == 0x2002 || (a == 0x2001 && b == 0);
            a & 0xe000 == 0x2000 && !tunnel && (a, b) != (0x2001, 0xdb8)
        }
    }
}

/// Which addresses may be asked. The tests have a server of their own.
#[derive(Clone, Copy)]
pub struct Reach {
    pub allowed: fn(IpAddr) -> bool,
    /// `None` is the usual one.
    pub port: Option<u16>,
}

pub const INTERNET: Reach = Reach {
    allowed: public,
    port: None,
};

impl Resolve for Reach {
    fn resolve(&self, name: Name) -> Resolving {
        let allowed = self.allowed;
        Box::pin(async move {
            // The port of the address itself takes the place of 0.
            let all = lookup_host((name.as_str(), 0)).await?;
            let all: Vec<SocketAddr> = all.filter(|one| allowed(one.ip())).collect();
            match all.is_empty() {
                true => Err(Private.into()),
                false => Ok(Box::new(all.into_iter()) as Addrs),
            }
        })
    }
}

fn fault(error: &reqwest::Error) -> Fault {
    let mut cause: Option<&(dyn Error + 'static)> = Some(error);
    while let Some(one) = cause {
        if one.is::<Private>() {
            return Fault::Private;
        }
        cause = one.source();
    }
    match tls::untrusted(error) {
        true => Fault::Untrusted,
        false => Fault::Unreachable,
    }
}

impl Reach {
    /// The address that is really asked, or `None` if none may be.
    pub fn check(self, mut url: Url) -> Option<Url> {
        // A number in the place of a name would not go through the lookup.
        url.domain()?;
        if url.scheme() == "http" {
            url.set_scheme("https").ok()?;
        }
        url.set_username("").ok()?;
        url.set_password(None).ok()?;
        (url.scheme() == "https" && url.port() == self.port).then_some(url)
    }

    /// Loads at most `most` bytes. `None` if it is still the version with the tag `known`. The
    /// caller has to limit the time.
    pub async fn get(
        self,
        tls: &ClientConfig,
        address: &str,
        most: usize,
        known: Option<&HeaderValue>,
    ) -> Result<Option<Answer>, Fault> {
        // shortcut: a connection for each request. Share them once mails with many pictures are
        // found to be slow.
        let http = Client::builder()
            .tls_backend_preconfigured(tls.clone())
            .https_only(true)
            .dns_resolver(self)
            .redirect(redirect::Policy::none())
            // Also after a redirect. A server may close the old one without a word, and what is
            // asked on it then gets lost.
            .pool_max_idle_per_host(0)
            .no_proxy()
            .retry(retry::never())
            .user_agent(PROGRAM)
            .build()
            .map_err(|_| Fault::Unreachable)?;
        let mut url = Url::parse(address).map_err(|_| Fault::Private)?;
        for _ in 0..=REDIRECTS {
            url = self.check(url).ok_or(Fault::Private)?;
            let mut request = http.get(url.clone());
            if let Some(tag) = known {
                request = request.header(header::IF_NONE_MATCH, tag);
            }
            let mut response = request.send().await.map_err(|error| fault(&error))?;
            let status = response.status();
            if status == StatusCode::NOT_MODIFIED && known.is_some() {
                return Ok(None);
            }
            if status.is_redirection() {
                let next = response.headers().get(header::LOCATION);
                let next = next.and_then(|next| url.join(next.to_str().ok()?).ok());
                url = next.ok_or(Fault::Refused)?;
                continue;
            }
            if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
                return Err(Fault::Unreachable);
            }
            if status != StatusCode::OK {
                return Err(Fault::Refused);
            }
            if response.content_length().unwrap_or(0) > most as u64 {
                return Err(Fault::TooLarge);
            }
            let tag = response.headers().get(header::ETAG).cloned();
            let mut body = Vec::new();
            while let Some(part) = response.chunk().await.map_err(|error| fault(&error))? {
                if body.len() + part.len() > most {
                    return Err(Fault::TooLarge);
                }
                body.extend_from_slice(&part);
            }
            return Ok(Some(Answer { body, tag }));
        }
        Err(Fault::Refused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_public_internet_is_reached() {
        for (address, expected) in [
            ("93.184.215.14", true),
            ("100.63.0.1", true),
            ("2606:2800:21f::1", true),
            ("127.0.0.1", false),
            ("0.0.0.0", false),
            ("10.1.2.3", false),
            ("172.16.0.1", false),
            ("192.168.1.1", false),
            ("169.254.169.254", false),
            ("100.100.100.100", false),
            ("198.18.0.1", false),
            ("224.0.0.1", false),
            ("255.255.255.255", false),
            ("::1", false),
            ("::", false),
            ("::ffff:192.168.1.1", false),
            ("fe80::1", false),
            ("fd7a:115c:a1e0::1", false),
            ("ff02::1", false),
            ("2002:c0a8:101::1", false),
        ] {
            assert_eq!(public(address.parse().unwrap()), expected, "{address}");
        }
        let check = |address: &str| INTERNET.check(Url::parse(address).unwrap());
        let real = |address: &str| check(address).map(String::from);
        assert_eq!(
            real("http://me:secret@a.test/1").as_deref(),
            Some("https://a.test/1")
        );
        for address in [
            "https://93.184.215.14/",
            "https://2130706433/",
            "https://0x7f.1/",
            "https://[::1]/",
            "https://a.test:8443/",
            "ftp://a.test/",
            "file:///etc/passwd",
        ] {
            assert_eq!(real(address), None, "{address}");
        }
    }
}
