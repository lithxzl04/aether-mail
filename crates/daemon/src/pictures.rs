//! Pictures from the internet in the HTML of a mail (ADR-0033). The window gets numbers in the
//! place of their addresses and asks for them by number, so only what stands in the mail is ever
//! asked for. Any stranger can write these addresses. Pictures attached to the mail keep their name.
use crate::mailbox::unless;
use aether_ipc::{PICTURE, invalid, picture_kind};
use reqwest::{
    Client, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    header, redirect, retry,
};
use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    ops::Range,
    os::unix::net::UnixStream,
    pin::pin,
    time::Duration,
};
use tokio::{net::lookup_host, time::timeout};
use tokio_rustls::rustls::ClientConfig;

/// Different pictures of one mail. The others keep their address, which leads nowhere.
const MOST: usize = 100;
const LONGEST: usize = 4096;
const LARGEST: usize = 5 << 20;
/// For one picture, with the lookup of its name and all redirects.
const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 10 });
const REDIRECTS: usize = 5;
/// Says as little as possible. Some servers refuse a request without it.
const PROGRAM: &str = "Mozilla/5.0";
/// Elements whose content is no HTML.
const RAW: [&str; 8] = [
    "style", "script", "textarea", "title", "xmp", "iframe", "noembed", "noframes",
];

/// The HTML with a number behind [`PICTURE`] in the place of each address of a picture, and the
/// addresses. What comes later in the HTML does not change the earlier numbers. For an attached
/// picture its `cid:` address stands there instead of a number.
pub fn number(html: &str) -> (String, Vec<String>) {
    let (mut out, mut found) = (String::with_capacity(html.len()), Vec::new());
    let (mut done, mut at) = (0, 0);
    while let Some(start) = html[at..].find('<').map(|to| at + to) {
        if html[start..].starts_with("<!--") {
            let end = html[start + 2..].find("-->");
            at = end.map_or(html.len(), |to| start + 2 + to + 3);
            continue;
        }
        if !html[start + 1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            at = start + 1;
            continue;
        }
        let Some(tag) = Tag::read(html, start + 1) else {
            break;
        };
        at = tag.end;
        for (place, text) in tag.changes(html, &mut found) {
            out.push_str(&html[done..place.start]);
            out.push_str(&text);
            done = place.end;
        }
        let name = html[tag.name].to_ascii_lowercase();
        if RAW.contains(&&*name) {
            at = close(html, at, &name);
        }
    }
    out.push_str(&html[done..]);
    (out, found)
}

/// Where the content of an element ends that holds no HTML.
fn close(html: &str, from: usize, name: &str) -> usize {
    let ends = html[from..].match_indices("</").map(|(to, _)| from + to);
    let mut ends = ends.filter(|end| {
        let word = html.as_bytes().get(end + 2..end + 2 + name.len());
        word.is_some_and(|word| word.eq_ignore_ascii_case(name.as_bytes()))
    });
    ends.next().unwrap_or(html.len())
}

struct Tag {
    name: Range<usize>,
    /// Names and values.
    attributes: Vec<(Range<usize>, Range<usize>)>,
    end: usize,
}

impl Tag {
    /// Reads it as a browser does. `None` if it never ends.
    fn read(html: &str, start: usize) -> Option<Self> {
        let bytes = html.as_bytes();
        let until = |from: usize, stop: &dyn Fn(u8) -> bool| {
            let rest = bytes.get(from..)?;
            rest.iter().position(|&byte| stop(byte)).map(|n| from + n)
        };
        let blank = |byte: u8| byte.is_ascii_whitespace();
        let mut at = until(start, &|b| blank(b) || matches!(b, b'/' | b'>'))?;
        let name = start..at;
        let mut attributes = Vec::new();
        loop {
            at = until(at, &|b| !blank(b) && b != b'/')?;
            if bytes[at] == b'>' {
                let end = at + 1;
                return Some(Self {
                    name,
                    attributes,
                    end,
                });
            }
            let end = until(at + 1, &|b| blank(b) || matches!(b, b'/' | b'>' | b'='))?;
            let key = at..end;
            at = until(end, &|b| !blank(b))?;
            if bytes[at] != b'=' {
                attributes.push((key, end..end));
                continue;
            }
            at = until(at + 1, &|b| !blank(b))?;
            let value = match bytes[at] {
                quote @ (b'"' | b'\'') => at + 1..until(at + 1, &|b| b == quote)?,
                _ => at..until(at, &|b| blank(b) || b == b'>')?,
            };
            // Behind the quote, if there was one.
            at = value.end + usize::from(value.start > at);
            attributes.push((key, value));
        }
    }

    /// What is written in the place of what, in order.
    fn changes(&self, html: &str, found: &mut Vec<String>) -> Vec<(Range<usize>, String)> {
        let picture = html[self.name.clone()].eq_ignore_ascii_case("img");
        let shown = !(picture && self.hidden(html));
        let mut changes = Vec::new();
        for (key, value) in &self.attributes {
            match &*html[key.clone()].to_ascii_lowercase() {
                // Which one WebKit takes, and when, would tell about the screen and the reader.
                "srcset" | "loading" => changes.push((key.start..key.start, "data-".into())),
                "src" if picture && shown => {
                    let place = place(&html[value.clone()], found);
                    changes.extend(place.map(|place| (value.clone(), place)));
                }
                "background" => {
                    let place = place(&html[value.clone()], found);
                    changes.extend(place.map(|place| (value.clone(), place)));
                }
                "style" if shown => {
                    let style = html[value.clone()].to_ascii_lowercase();
                    for (at, word) in style.match_indices("url(") {
                        let start = value.start + at + word.len();
                        let Some(length) = html[start..value.end].find(')') else {
                            break;
                        };
                        let inside = start..start + length;
                        let place = place(&html[inside.clone()], found);
                        changes.extend(place.map(|place| (inside, place)));
                    }
                }
                _ => {}
            }
        }
        changes
    }

    /// Whether nobody can see this picture. It is only there to tell its sender something.
    fn hidden(&self, html: &str) -> bool {
        let mut size = [None; 2];
        // The style comes last, because it counts more.
        for (key, value) in &self.attributes {
            match &*html[key.clone()].to_ascii_lowercase() {
                "width" => size[0] = pixels(&html[value.clone()]),
                "height" => size[1] = pixels(&html[value.clone()]),
                _ => {}
            }
        }
        for (key, value) in &self.attributes {
            if !html[key.clone()].eq_ignore_ascii_case("style") {
                continue;
            }
            for rule in html[value.clone()].to_ascii_lowercase().split(';') {
                let Some((name, value)) = rule.split_once(':') else {
                    continue;
                };
                let value = value.split('!').next().unwrap_or_default().trim();
                match (name.trim(), value) {
                    ("display", "none") | ("visibility", "hidden") | ("opacity", "0") => {
                        return true;
                    }
                    ("width", value) => size[0] = pixels(value),
                    ("height", value) => size[1] = pixels(value),
                    _ => {}
                }
            }
        }
        let [width, height] = size;
        let mut sizes = width.into_iter().chain(height);
        // A line that is 600 pixels wide can be seen.
        sizes.clone().any(|size| size <= 0.0)
            || (size != [None; 2] && sizes.all(|size| size <= 1.0))
    }
}

/// `None` if the picture decides, and something large if it depends on the page.
fn pixels(size: &str) -> Option<f64> {
    let size = size.trim();
    if size.is_empty() || size.eq_ignore_ascii_case("auto") {
        return None;
    }
    let number = size.strip_suffix("px").unwrap_or(size);
    Some(number.trim().parse().unwrap_or(f64::INFINITY))
}

/// What takes the place of an address, if it leads to the internet or into the mail.
fn place(raw: &str, found: &mut Vec<String>) -> Option<String> {
    let text = decode(raw);
    let text = text.trim_matches(|c: char| c.is_ascii_whitespace() || matches!(c, '"' | '\''));
    let starts = |with: &str| {
        let start = text.as_bytes().get(..with.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(with.as_bytes()))
    };
    let address = if starts("https://") || starts("http://") {
        text.to_owned()
    } else if starts("//") {
        format!("https:{text}")
    } else if starts("cid:") {
        // It must not end the attribute that it is written into.
        let fits = |c: char| c.is_ascii_graphic() && !"\"'`<>&()\\".contains(c);
        return text.chars().all(fits).then(|| format!("{PICTURE}:{text}"));
    } else {
        return None;
    };
    let known = found.iter().position(|one| *one == address);
    let number = match known {
        Some(number) => number,
        None if found.len() < MOST && address.len() <= LONGEST => {
            found.push(address);
            found.len() - 1
        }
        None => return None,
    };
    Some(format!("{PICTURE}:{number}"))
}

/// Resolves the entities that an address can have.
fn decode(raw: &str) -> String {
    let (mut text, mut rest) = (String::with_capacity(raw.len()), raw);
    while let Some(at) = rest.find('&') {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity = rest.find(';').filter(|end| *end <= 8);
        let sign = entity.and_then(|end| match &rest[1..end] {
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            name => {
                let number = name.strip_prefix('#')?;
                let number = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16),
                    None => number.parse(),
                };
                char::from_u32(number.ok()?)
            }
        });
        let length = match (sign, entity) {
            (Some(sign), Some(end)) => {
                text.push(sign);
                end + 1
            }
            _ => {
                text.push('&');
                1
            }
        };
        rest = &rest[length..];
    }
    text + rest
}

/// Whether an address belongs to the public internet. All others are at home, on this computer or
/// in a private network, and a mail must not reach those.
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
        // shortcut: a network that has only IPv6 and translates to IPv4 gets no pictures from
        // servers with only IPv4. Allow 64:ff9b::/96 once somebody has such a network.
        IpAddr::V6(address) => {
            let [a, b, ..] = address.segments();
            let tunnel = a == 0x2002 || (a == 0x2001 && b == 0);
            a & 0xe000 == 0x2000 && !tunnel && (a, b) != (0x2001, 0xdb8)
        }
    }
}

/// Which addresses may be asked. The tests have a server of their own.
#[derive(Clone, Copy)]
struct Reach {
    allowed: fn(IpAddr) -> bool,
    /// `None` is the usual one.
    port: Option<u16>,
}

const INTERNET: Reach = Reach {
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
                true => Err("no public address".into()),
                false => Ok(Box::new(all.into_iter()) as Addrs),
            }
        })
    }
}

impl Reach {
    /// The address that is really asked, or `None` if none may be.
    fn check(self, mut url: Url) -> Option<Url> {
        // A number in the place of a name would not go through the lookup.
        url.domain()?;
        if url.scheme() == "http" {
            url.set_scheme("https").ok()?;
        }
        url.set_username("").ok()?;
        url.set_password(None).ok()?;
        (url.scheme() == "https" && url.port() == self.port).then_some(url)
    }

    async fn load(self, tls: &ClientConfig, address: &str) -> Option<Vec<u8>> {
        // shortcut: a connection for each picture. Share them once mails with many pictures are
        // found to be slow.
        let http = Client::builder()
            .tls_backend_preconfigured(tls.clone())
            .https_only(true)
            .dns_resolver(self)
            .redirect(redirect::Policy::none())
            .no_proxy()
            .retry(retry::never())
            .user_agent(PROGRAM)
            .build()
            .ok()?;
        let mut url = Url::parse(address).ok()?;
        for _ in 0..=REDIRECTS {
            url = self.check(url)?;
            let mut response = http.get(url.clone()).send().await.ok()?;
            if response.status().is_redirection() {
                let next = response.headers().get(header::LOCATION)?;
                url = url.join(next.to_str().ok()?).ok()?;
                continue;
            }
            let announced = response.content_length().unwrap_or(0);
            if response.status() != 200 || announced > LARGEST as u64 {
                return None;
            }
            let mut picture = Vec::new();
            while let Some(part) = response.chunk().await.ok()? {
                if picture.len() + part.len() > LARGEST {
                    return None;
                }
                picture.extend_from_slice(&part);
            }
            return picture_kind(&picture).map(|_| picture);
        }
        None
    }

    fn fetch(
        self,
        tls: &ClientConfig,
        address: &str,
        client: &UnixStream,
    ) -> io::Result<Option<Vec<u8>>> {
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime.enable_all().build()?;
        // It is the same socket for both, and the next question is waited for as before.
        client.set_nonblocking(true)?;
        let loaded = runtime.block_on(async {
            // Nothing may be sent before the answer, so the client is gone, as after a lock.
            let socket = tokio::net::UnixStream::from_std(client.try_clone()?)?;
            let gone = pin!(async { drop(socket.readable().await) });
            unless(gone, timeout(PATIENCE, self.load(tls, address)))
                .await
                .ok_or_else(invalid)
        });
        // Never wait here for a lookup.
        runtime.shutdown_background();
        client.set_nonblocking(false)?;
        Ok(loaded?.ok().flatten())
    }
}

/// Loads a picture on the thread of its client, apart from all mail. `None` if there is no picture
/// at this address, or none that may be loaded. An error means that the client is gone.
pub fn fetch(
    tls: &ClientConfig,
    address: &str,
    client: &UnixStream,
) -> io::Result<Option<Vec<u8>>> {
    INTERNET.fetch(tls, address, client)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tls::tests::{encrypt, trusting};
    use std::{
        io::{BufRead, BufReader, Write},
        net::{Shutdown, TcpListener},
        sync::mpsc,
        thread,
        time::Instant,
    };

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    fn addresses(html: &str) -> Vec<String> {
        number(html).1
    }

    #[test]
    fn addresses_of_pictures_become_numbers_and_nothing_else_changes() {
        let (html, found) = number(
            "<p>src=https://a.test/no <a href='https://a.test/no'>x</a>\
            <IMG alt=\"a > b\" SRC=https://a.test/1?a=1&amp;b=2><img src='//a.test/2'/>\
            <img src = \" http://a.test/3 \" srcset='https://a.test/no 2x' loading=lazy>\
            <td background=\"https://a.test/4\" style=\"color:red;background:#fff \
            url(&quot;https://a.test/5&quot;) top, URL('https://a.test/1?a=1&b=2')\">\
            <img src=cid:a@b><img src='data:image/png;base64,x'><img src=/6><img src=ftp://a/7>é",
        );
        assert_eq!(
            found,
            [
                "https://a.test/1?a=1&b=2",
                "https://a.test/2",
                "http://a.test/3",
                "https://a.test/4",
                "https://a.test/5"
            ]
        );
        assert_eq!(
            html,
            "<p>src=https://a.test/no <a href='https://a.test/no'>x</a>\
            <IMG alt=\"a > b\" SRC=aether-picture:0><img src='aether-picture:1'/>\
            <img src = \"aether-picture:2\" data-srcset='https://a.test/no 2x' data-loading=lazy>\
            <td background=\"aether-picture:3\" style=\"color:red;background:#fff \
            url(aether-picture:4) top, URL(aether-picture:0)\">\
            <img src=aether-picture:cid:a@b><img src='data:image/png;base64,x'><img src=/6>\
            <img src=ftp://a/7>é"
        );
        let (html, found) = number("<img src='CID:a&quot;b'><td style='x:url( \"cid:a%40b\" )'>");
        let expected = "<img src='CID:a&quot;b'><td style='x:url(aether-picture:cid:a%40b)'>";
        assert_eq!((&*html, found.len()), (expected, 0));
    }

    #[test]
    fn what_is_no_picture_of_the_page_is_left_alone() {
        let one = "<img src=https://a.test/1>";
        for html in [
            format!("<!-- {one} -->"),
            format!("<!--[if mso]>{one}<![endif]-->"),
            format!("<style>a:hover {{ background: url(https://a.test/2) }} {one}</STYLE>"),
            format!("<title>{one}</title>"),
            format!("<textarea>{one}"),
            "<video poster=https://a.test/1><source src=https://a.test/2></video>".into(),
            "<iframe src=https://a.test/1></iframe><link href=https://a.test/2>".into(),
            // It never ends.
            "<img src='https://a.test/1".into(),
            "<img src=https://a.test/1".into(),
        ] {
            assert_eq!(number(&html), (html.clone(), Vec::new()));
        }
        assert_eq!(addresses(&format!("<!-->{one}")), ["https://a.test/1"]);
        assert_eq!(addresses(&format!("<style></style>{one}")).len(), 1);
        assert_eq!(addresses(&format!("1 < 2 <3 </p>{one}")).len(), 1);
        // The rest of a mail that was cut does not change the numbers before it.
        let start = "<img src=https://a.test/1><img src=https://a.test/2>";
        let more = format!("{start}<img src=https://a.test/3>");
        assert_eq!(addresses(&more)[..2], addresses(start));
        // Nobody can make this large.
        let many = (0..MOST + 9).map(|n| format!("<img src=https://a.test/{n}>"));
        let (html, found) = number(&many.collect::<String>());
        assert_eq!(found.len(), MOST);
        assert!(html.contains("aether-picture:99>") && html.contains("https://a.test/100>"));
        assert!(addresses(&format!("<img src=https://a.test/{}>", "a".repeat(LONGEST))).is_empty());
    }

    #[test]
    fn invisible_pictures_are_not_loaded() {
        for (attributes, loaded) in [
            ("", true),
            ("width=1 height=1", false),
            ("width='1px' height=\"0\"", false),
            ("height=1", false),
            ("width=0", false),
            ("width=600 height=1", true),
            ("width=100% height=1", true),
            ("width=1 height=1 style='width:90px;height:auto'", true),
            ("style='height: 1px !important; width:1px'", false),
            ("style='DISPLAY : none'", false),
            ("style='visibility:hidden;border:0'", false),
            ("style='border:0;opacity:0'", false),
            ("style='display:block;width:auto' width=20", true),
            ("style='max-width:1px'", true),
        ] {
            let html = format!("<img {attributes} src=https://a.test/1>");
            assert_eq!(addresses(&html).len(), usize::from(loaded), "{html}");
        }
        // Only the picture itself counts.
        assert_eq!(addresses("<td width=1 background=//a.test/1>").len(), 1);
    }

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

    /// Answers each path in its own way, and tells what it was asked.
    fn server() -> (Reach, mpsc::Receiver<String>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tell, told) = mpsc::channel();
        thread::spawn(move || {
            for socket in listener.incoming() {
                let (socket, tell) = (socket.unwrap(), tell.clone());
                thread::spawn(move || {
                    let mut stream = BufReader::new(encrypt(&socket));
                    let mut request = String::new();
                    while !request.ends_with("\r\n\r\n") {
                        if stream.read_line(&mut request).unwrap_or(0) == 0 {
                            return;
                        }
                    }
                    let path = request.split(' ').nth(1).unwrap().to_owned();
                    tell.send(request).unwrap();
                    let whole = |body: &[u8]| {
                        let head =
                            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len());
                        [head.as_bytes(), body].concat()
                    };
                    let to = |place: &str| {
                        format!(
                            "HTTP/1.1 302 Found\r\nLocation: {place}\r\nContent-Length: 0\r\n\r\n"
                        )
                        .into_bytes()
                    };
                    let answer = match &*path {
                        "/picture" => whole(PNG),
                        "/there" => to("/picture"),
                        "/round" => to("/round"),
                        "/number" => to(&format!("https://127.0.0.1:{port}/picture")),
                        "/port" => to("https://localhost/picture"),
                        "/page" => whole(b"<html>"),
                        "/large" => b"HTTP/1.1 200 OK\r\nContent-Length: 6000000\r\n\r\n".to_vec(),
                        "/endless" => {
                            let start = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
                            [&start[..], PNG, &vec![0; LARGEST]].concat()
                        }
                        "/slow" => {
                            thread::sleep(PATIENCE * 2);
                            whole(PNG)
                        }
                        _ => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(),
                    };
                    let _ = stream.get_mut().write_all(&answer);
                    let _ = stream.get_mut().flush();
                    let _ = socket.shutdown(Shutdown::Write);
                });
            }
        });
        let reach = Reach {
            allowed: |_| true,
            port: Some(port),
        };
        (reach, told)
    }

    #[test]
    fn a_picture_is_loaded_within_limits_and_says_little() {
        let (reach, told) = server();
        let (client, _other) = UnixStream::pair().unwrap();
        let port = reach.port.unwrap();
        let get = |path: &str| {
            let address = format!("https://localhost:{port}{path}");
            reach.fetch(&trusting(), &address, &client).unwrap()
        };
        assert_eq!(get("/picture").as_deref(), Some(PNG));
        let request = told.recv().unwrap().to_ascii_lowercase();
        let mut heads: Vec<_> = request.lines().filter_map(|l| l.split_once(':')).collect();
        heads.sort_unstable();
        let host = format!(" localhost:{port}");
        assert_eq!(
            heads,
            [
                ("accept", " */*"),
                ("host", &host),
                ("user-agent", " mozilla/5.0")
            ]
        );
        assert_eq!(get("/there").as_deref(), Some(PNG));
        for path in [
            "/round", "/number", "/port", "/page", "/large", "/endless", "/gone",
        ] {
            assert_eq!(get(path), None, "{path}");
        }
        let start = Instant::now();
        assert_eq!(get("/slow"), None);
        assert!(start.elapsed() < PATIENCE * 2);
        // An address without encryption gets it too.
        let plain = format!("http://localhost:{port}/picture");
        let loaded = reach.fetch(&trusting(), &plain, &client).unwrap();
        assert_eq!(loaded.as_deref(), Some(PNG));

        // Nobody is asked if the name leads home, or if the certificate is wrong.
        while told.try_recv().is_ok() {}
        let home = Reach {
            allowed: public,
            ..reach
        };
        let address = format!("https://localhost:{port}/picture");
        assert_eq!(home.fetch(&trusting(), &address, &client).unwrap(), None);
        let system = crate::tls::trust().unwrap();
        assert_eq!(reach.fetch(&system, &address, &client).unwrap(), None);
        assert!(told.try_recv().is_err());
    }

    #[test]
    fn a_lock_ends_it() {
        let (reach, told) = server();
        let (client, other) = UnixStream::pair().unwrap();
        let address = format!("https://localhost:{}/slow", reach.port.unwrap());
        let lock = thread::spawn(move || {
            told.recv().unwrap();
            other.shutdown(Shutdown::Both).unwrap();
            Instant::now()
        });
        assert!(reach.fetch(&trusting(), &address, &client).is_err());
        assert!(lock.join().unwrap().elapsed() < Duration::from_millis(500));
    }
}
