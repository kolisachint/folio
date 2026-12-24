//! The little of HTTP/1.1 the phone page needs, over std sockets, with a
//! time limit on every wait. One request for each connection.

use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const MAX_HEAD: usize = 16 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct Times {
    /// For the whole request line and all headers.
    pub head: Duration,
    /// Longest silence inside a body.
    pub idle: Duration,
    /// A body must bring `min_bytes` in every `window`.
    pub window: Duration,
    pub min_bytes: u64,
}

impl Default for Times {
    fn default() -> Times {
        Times {
            head: Duration::from_secs(6),
            idle: Duration::from_secs(20),
            window: Duration::from_secs(30),
            min_bytes: 32 * 1024,
        }
    }
}

#[derive(Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    query: String,
    headers: Vec<(String, String)>,
    /// Body bytes that came together with the headers.
    rest: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// A query value, decoded. `Err` when it is not UTF-8.
    pub fn param(&self, key: &str) -> Result<Option<String>, ()> {
        for pair in self.query.split('&') {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            if k == key {
                return decode(v).map(Some).ok_or(());
            }
        }
        Ok(None)
    }

    pub fn cookies<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers
            .iter()
            .filter(|(n, _)| n == "cookie")
            .flat_map(|(_, v)| v.split(';'))
            .filter_map(move |c| c.trim().strip_prefix(name)?.strip_prefix('='))
    }

    pub fn length(&self) -> Option<u64> {
        self.header("content-length")?.parse().ok()
    }
}

fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = |c: u8| (c as char).to_digit(16);
            let (h, l) = (hex(*b.get(i + 1)?)?, hex(*b.get(i + 2)?)?);
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Reads the request line and headers. `Err(Some(status))` can still be
/// answered; `Err(None)` means the client is gone or too slow.
pub fn read_head(mut s: &TcpStream, times: &Times) -> Result<Request, Option<u16>> {
    let deadline = Instant::now() + times.head;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let end = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || s.set_read_timeout(Some(left)).is_err() {
            return Err(None);
        }
        let n = match s.read(&mut chunk) {
            Ok(0) => return Err(None),
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(None),
        };
        let from = buf.len().saturating_sub(3);
        buf.extend_from_slice(&chunk[..n]);
        if let Some(p) = buf[from..].windows(4).position(|w| w == b"\r\n\r\n") {
            break from + p;
        }
        if buf.len() > MAX_HEAD {
            return Err(Some(431));
        }
    };
    let rest = buf.split_off(end + 4);
    buf.truncate(end);
    parse(&buf, rest).ok_or(Some(400))
}

fn parse(head: &[u8], rest: Vec<u8>) -> Option<Request> {
    let mut lines = std::str::from_utf8(head).ok()?.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target, version) = (first.next()?, first.next()?, first.next()?);
    if first.next().is_some() || !version.starts_with("HTTP/1.") || !target.starts_with('/') {
        return None;
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        let (name, value) = line.split_once(':')?;
        if name.is_empty() || name.contains([' ', '\t']) || line.contains(['\r', '\n', '\0']) {
            return None;
        }
        let name = name.to_ascii_lowercase();
        // Two of these would let two readers see two different requests.
        if matches!(name.as_str(), "host" | "content-length" | "origin")
            && headers.iter().any(|(n, _)| *n == name)
        {
            return None;
        }
        headers.push((name, value.trim().to_string()));
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let req = Request {
        method: method.to_string(),
        path: path.to_string(),
        query: query.to_string(),
        headers,
        rest,
    };
    // Bodies come with a plain length only.
    let digits = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
    if req.header("transfer-encoding").is_some()
        || req
            .header("content-length")
            .is_some_and(|v| !digits(v) || req.length().is_none())
    {
        return None;
    }
    Some(req)
}

/// The body of a request, never past its declared length.
pub struct Body<'a> {
    s: &'a TcpStream,
    rest: Vec<u8>,
    left: u64,
    /// curl waits for a "go on" before it sends a large file.
    ask: bool,
    times: Times,
    since: Instant,
    got: u64,
}

impl<'a> Body<'a> {
    pub fn new(s: &'a TcpStream, req: &mut Request, times: Times) -> Body<'a> {
        let left = req.length().unwrap_or(0);
        let ask = req.rest.is_empty()
            && req
                .header("expect")
                .is_some_and(|v| v.eq_ignore_ascii_case("100-continue"));
        Body {
            s,
            rest: std::mem::take(&mut req.rest),
            left,
            ask,
            times,
            since: Instant::now(),
            got: 0,
        }
    }

    /// Reads and drops what is left, up to `max` bytes, so that the client
    /// gets to read our answer instead of a broken connection.
    pub fn drain(&mut self, max: u64) {
        if self.ask {
            return; // It never started to send.
        }
        let mut buf = [0u8; 16 * 1024];
        let mut total = 0;
        while total < max {
            match self.read(&mut buf) {
                Ok(0) | Err(_) => return,
                Ok(n) => total += n as u64,
            }
        }
    }
}

impl Read for Body<'_> {
    /// `Ok(0)` only at the end of the whole body.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let want = buf
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        if want == 0 {
            return Ok(0);
        }
        if std::mem::take(&mut self.ask) {
            let mut w = self.s;
            w.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
        }
        let n = if self.rest.is_empty() {
            if self.since.elapsed() >= self.times.window {
                if self.got < self.times.min_bytes {
                    return Err(ErrorKind::TimedOut.into());
                }
                self.since = Instant::now();
                self.got = 0;
            }
            self.s.set_read_timeout(Some(self.times.idle))?;
            loop {
                match self.s.read(&mut buf[..want]) {
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    r => break r?,
                }
            }
        } else {
            let n = want.min(self.rest.len());
            buf[..n].copy_from_slice(&self.rest[..n]);
            self.rest.drain(..n);
            n
        };
        if n == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        self.got += n as u64;
        Ok(n)
    }
}

/// Sends a file: the headers, and the bytes unless `head_only`. `lines` is
/// header lines, each ending in CRLF. `more` is asked between the pieces.
/// Returns whether the client took everything.
pub fn send_file(
    mut s: &TcpStream,
    kind: &str,
    lines: &str,
    file: &std::fs::File,
    size: u64,
    head_only: bool,
    more: &dyn Fn() -> bool,
) -> bool {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {size}\r\n{lines}\
         Accept-Ranges: none\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Referrer-Policy: no-referrer\r\n\
         Cross-Origin-Resource-Policy: same-origin\r\n\
         Cache-Control: private, no-store\r\n\
         Connection: close\r\n\r\n"
    );
    let _ = s.set_write_timeout(Some(Duration::from_secs(20)));
    if s.write_all(head.as_bytes()).is_err() || head_only {
        return false;
    }
    let mut file = file.take(size);
    let mut buf = vec![0u8; 64 * 1024];
    let mut left = size;
    while left > 0 {
        let n = match file.read(&mut buf) {
            Ok(n) if n > 0 && more() => n,
            _ => return false,
        };
        if s.write_all(&buf[..n]).is_err() {
            return false;
        }
        left -= n as u64;
    }
    // The client closes, or stays quiet, once it has all of it.
    let _ = s.shutdown(std::net::Shutdown::Write);
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    !matches!(s.read(&mut [0u8; 16]), Err(e) if e.kind() == ErrorKind::ConnectionReset)
}

/// Sends a whole answer. `extra` is header lines, each ending in CRLF.
pub fn reply(mut s: &TcpStream, status: u16, kind: &str, extra: &str, body: &str) {
    let text = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        421 => "Misdirected Request",
        422 => "Unprocessable Content",
        431 => "Request Header Fields Too Large",
        507 => "Insufficient Storage",
        _ => "Internal Server Error",
    };
    let length = if status == 204 {
        String::new()
    } else {
        format!("Content-Type: {kind}\r\nContent-Length: {}\r\n", body.len())
    };
    let csp = if extra.contains("Content-Security-Policy:") {
        ""
    } else {
        "Content-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\n"
    };
    let all = format!(
        "HTTP/1.1 {status} {text}\r\n{length}{csp}{extra}\
         X-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: DENY\r\n\
         Referrer-Policy: no-referrer\r\n\
         Cross-Origin-Resource-Policy: same-origin\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n{body}"
    );
    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
    let _ = s.write_all(all.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Option<Request> {
        parse(s.as_bytes(), Vec::new())
    }

    #[test]
    fn parses_and_decodes() {
        let r = p("PUT /api/book?name=%E0%A4%88+a%2Fb&shelf= HTTP/1.1\r\nHost: x\r\nCookie: a=1; folio=zz").unwrap();
        assert_eq!(r.param("name"), Ok(Some("ई+a/b".into())));
        assert_eq!(r.param("shelf"), Ok(Some(String::new())));
        assert_eq!(r.param("id"), Ok(None));
        assert_eq!(r.cookies("folio").collect::<Vec<_>>(), ["zz"]);
        assert!(p("GET /?a=%FF HTTP/1.1").unwrap().param("a").is_err());
        assert!(p("GET /?a=%4 HTTP/1.1").unwrap().param("a").is_err());
    }

    #[test]
    fn unclear_requests_are_refused() {
        for bad in [
            "GET / HTTP/1.1\r\nHost: a\r\nHost: b",
            "GET / HTTP/1.1\r\nHost : a",
            "GET / HTTP/1.1\r\n folded: a",
            "GET http://a/ HTTP/1.1",
            "GET / HTTP/2",
            "GET /",
            "PUT / HTTP/1.1\r\nTransfer-Encoding: chunked",
            "PUT / HTTP/1.1\r\nContent-Length: +5",
            "PUT / HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 6",
            "PUT / HTTP/1.1\r\nContent-Length: 99999999999999999999999",
        ] {
            assert!(p(bad).is_none(), "{bad:?}");
        }
    }
}
