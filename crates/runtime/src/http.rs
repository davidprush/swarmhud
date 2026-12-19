//! Local-only HTTP/1.1 client for engine servers (no dependencies). Endpoints are loopback TCP
//! ("http://127.0.0.1:PORT", "http://localhost:PORT", `"http://[::1]:PORT"`) or a Unix socket
//! ("unix:/path/to.sock"). Anything else is refused before a socket is opened, and "localhost" is
//! never resolved through DNS: it is connected as 127.0.0.1.

use crate::RuntimeError;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

/// Where an engine server listens. Only local endpoints can be constructed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Endpoint {
    /// Loopback TCP.
    Tcp(SocketAddr),
    /// Unix domain socket path.
    Unix(String),
}

impl Endpoint {
    /// Parse and check an endpoint URL. Non-local hosts are refused with [RuntimeError::NotLocal].
    pub fn parse(url: &str) -> Result<Endpoint, RuntimeError> {
        let bad = || RuntimeError::NotLocal(url.to_string());
        if let Some(p) = url.strip_prefix("unix:") {
            return if p.starts_with('/') { Ok(Endpoint::Unix(p.to_string())) } else { Err(bad()) };
        }
        let rest = url.strip_prefix("http://").ok_or_else(bad)?;
        let auth = rest.split('/').next().unwrap_or("");
        if auth.contains('@') { return Err(bad()); }
        let (host, port) = if let Some(h) = auth.strip_prefix('[') {
            let (h, p) = h.split_once("]:").ok_or_else(bad)?;
            (h, p)
        } else {
            auth.rsplit_once(':').ok_or_else(bad)?
        };
        let port: u16 = port.parse().map_err(|_| bad())?;
        let ip: std::net::IpAddr = match host {
            "127.0.0.1" | "localhost" => Ipv4Addr::LOCALHOST.into(),
            "::1" => Ipv6Addr::LOCALHOST.into(),
            _ => return Err(bad()),
        };
        Ok(Endpoint::Tcp(SocketAddr::new(ip, port)))
    }
    /// True for every constructed endpoint (kept as an explicit check for tests and callers).
    pub fn is_local(&self) -> bool {
        match self { Endpoint::Tcp(a) => a.ip().is_loopback(), Endpoint::Unix(p) => p.starts_with('/') }
    }
    /// Display form.
    pub fn url(&self) -> String {
        match self { Endpoint::Tcp(a) => format!("http://{a}"), Endpoint::Unix(p) => format!("unix:{p}") }
    }
    fn connect(&self, timeout: Duration) -> std::io::Result<Box<dyn Stream>> {
        match self {
            Endpoint::Tcp(a) => {
                let s = TcpStream::connect_timeout(a, timeout)?;
                s.set_read_timeout(Some(Duration::from_secs(600)))?;
                Ok(Box::new(s))
            }
            #[cfg(unix)]
            Endpoint::Unix(p) => {
                let s = std::os::unix::net::UnixStream::connect(p)?;
                s.set_read_timeout(Some(Duration::from_secs(600)))?;
                Ok(Box::new(s))
            }
            #[cfg(not(unix))]
            Endpoint::Unix(_) => Err(std::io::Error::other("unix sockets unsupported")),
        }
    }
}

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

/// A response: status and a body reader (chunked transfer decoded).
pub struct Response {
    /// HTTP status code.
    pub status: u16,
    body: BufReader<Body>,
}

impl Response {
    /// Read the whole body.
    pub fn text(mut self) -> std::io::Result<String> {
        let mut s = String::new();
        self.body.read_to_string(&mut s)?;
        Ok(s)
    }
    /// Read the next line of the body (for server-sent events), without the line ending.
    pub fn line(&mut self) -> std::io::Result<Option<String>> {
        let mut s = String::new();
        if self.body.read_line(&mut s)? == 0 { return Ok(None); }
        while s.ends_with('\n') || s.ends_with('\r') { s.pop(); }
        Ok(Some(s))
    }
}

struct Body { inner: BufReader<Box<dyn Stream>>, chunked: bool, left: usize, done: bool }

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.done || buf.is_empty() { return Ok(0); }
        if !self.chunked { return self.inner.read(buf); }
        if self.left == 0 {
            let mut l = String::new();
            self.inner.read_line(&mut l)?;
            if l.trim().is_empty() { l.clear(); self.inner.read_line(&mut l)?; }
            let n = usize::from_str_radix(l.trim().split(';').next().unwrap_or(""), 16).map_err(|_| std::io::Error::other("bad chunk"))?;
            if n == 0 { self.done = true; return Ok(0); }
            self.left = n;
        }
        let k = buf.len().min(self.left);
        let n = self.inner.read(&mut buf[..k])?;
        if n == 0 { self.done = true; }
        self.left -= n;
        if self.left == 0 { let mut crlf = [0u8; 2]; let _ = self.inner.read_exact(&mut crlf); }
        Ok(n)
    }
}

/// Send one request (GET when body is None, else POST with a JSON body).
pub fn request(ep: &Endpoint, path: &str, body: Option<&str>) -> Result<Response, RuntimeError> {
    if !ep.is_local() { return Err(RuntimeError::NotLocal(ep.url())); }
    let io = |e: std::io::Error| RuntimeError::Backend(format!("{}: {e}", ep.url()));
    let mut s = ep.connect(Duration::from_secs(3)).map_err(io)?;
    let host = match ep { Endpoint::Tcp(a) => a.to_string(), Endpoint::Unix(_) => "localhost".into() };
    let req = match body {
        Some(b) => format!("POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nAccept: text/event-stream, application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len()),
        None => format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"),
    };
    s.write_all(req.as_bytes()).map_err(io)?;
    s.flush().map_err(io)?;
    let mut r = BufReader::new(s);
    let mut status_line = String::new();
    r.read_line(&mut status_line).map_err(io)?;
    let status: u16 = status_line.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or_else(|| RuntimeError::Backend(format!("bad status line {status_line:?}")))?;
    let mut chunked = false;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).map_err(io)? == 0 { break; }
        let h = h.trim_end();
        if h.is_empty() { break; }
        if let Some((k, v)) = h.split_once(':') {
            if k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked") { chunked = true; }
        }
    }
    Ok(Response { status, body: BufReader::new(Body { inner: r, chunked, left: 0, done: false }) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_local_endpoints_parse() {
        for ok in ["http://127.0.0.1:18430", "http://localhost:8080/v1", "http://[::1]:9000", "unix:/tmp/x.sock"] {
            let e = Endpoint::parse(ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
            assert!(e.is_local(), "{ok}");
        }
        for bad in ["https://api.openai.com/v1", "http://10.77.0.12:8080", "http://192.168.1.5:80", "http://example.com:80",
                    "http://127.0.0.1.evil.com:80", "http://user@127.0.0.1:80", "unix:relative.sock", "ftp://127.0.0.1:21",
                    "http://0.0.0.0:80", "http://127.0.0.2:80", "http://localhost.:80"] {
            assert!(matches!(Endpoint::parse(bad), Err(RuntimeError::NotLocal(_))), "{bad} accepted");
        }
        assert_eq!(Endpoint::parse("http://localhost:7").unwrap(), Endpoint::Tcp("127.0.0.1:7".parse().unwrap()));
    }
}
