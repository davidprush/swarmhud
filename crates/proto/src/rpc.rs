//! SWM1 signed requests and responses: canonical HTTP/1.1 text and the HMAC inputs.
//!
//! Upstream (alesha-pro/llm.asm, alesha-pro/baremetal-swarm, under 00-engine/baremetal/): swarm/http.inc (sw_sign_q, sw_sign_r, sw_x, sw_request, sw_dispatch, sw_response) and
//! tests/test_swarm_http.py request() (commit 70add6f8). MAC inputs:
//!   SWM1-Q: b'SWM1-Q' + run + pack('!BBQQQBB', src, dst, src_boot, dst_boot, counter, method, len(path)) + path
//!           + ip(dst) + pack('!HH', 8080, len(body)) + body; tag = `HMAC(pair_key, msg)[:16]` as 32 lowercase hex
//!           in "Authorization: Bearer ".
//!   SWM1-R: b'SWM1-R' + sha256(SWM1-Q msg) + pack('!HH', code, len(body)) + body; tag in "X-Swarm-Auth: ".
//! Header order is fixed (v1); the only freedom is trailing spaces after "Connection: close".

use crate::beacon::node_ip;
use crate::{paths, HTTP_PORT, MAX_BODY};
use std::fmt;

/// Largest request or response on the wire.
pub const WIRE_MAX: usize = 1280;
/// Largest header block, including the blank line.
pub const HEADER_MAX: usize = 512;
/// Length of an X-Swarm value: "s/d/" + 3 x 16 hex + 2 slashes.
pub const X_SWARM_LEN: usize = 54;
/// Hex tag length (16 bytes).
pub const TAG_HEX_LEN: usize = 32;

/// The four SWM1 routes (http.inc sw_paths, in order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// GET /swarm/status.
    Status,
    /// POST /swarm/msg.
    Msg,
    /// GET /swarm/fault.
    Fault,
    /// POST /swarm/patch.
    Patch,
}

impl Route {
    /// Request path.
    pub fn path(self) -> &'static str {
        match self { Route::Status => paths::STATUS, Route::Msg => paths::MSG, Route::Fault => paths::FAULT, Route::Patch => paths::PATCH }
    }
    /// POST routes carry a JSON body.
    pub fn is_post(self) -> bool { matches!(self, Route::Msg | Route::Patch) }
    /// Method byte in the MAC input: 1 GET, 2 POST.
    pub fn method_code(self) -> u8 { if self.is_post() { 2 } else { 1 } }
    /// Method text.
    pub fn method(self) -> &'static str { if self.is_post() { "POST" } else { "GET" } }
}

/// The X-Swarm pair in wire order: src, dst, the two boot ids and the request counter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XSwarm {
    /// Requesting node.
    pub src: u8,
    /// Serving node.
    pub dst: u8,
    /// Requester boot id.
    pub src_boot: u64,
    /// Server boot id.
    pub dst_boot: u64,
    /// Request counter (per pair, starts at 1, strictly increasing; a retry repeats it).
    pub counter: u64,
}

impl XSwarm {
    /// "src/dst/boot16hex/boot16hex/counter16hex" (sw_x).
    pub fn value(&self) -> String { format!("{}/{}/{:016x}/{:016x}/{:016x}", self.src, self.dst, self.src_boot, self.dst_boot, self.counter) }

    /// Strict parse of the 54-byte value: single digits 1..=3 and lowercase 16-digit hex.
    pub fn parse(v: &[u8]) -> Option<XSwarm> {
        if v.len() != X_SWARM_LEN || v[1] != b'/' || v[3] != b'/' || v[20] != b'/' || v[37] != b'/' { return None; }
        let digit = |c: u8| if (b'1'..=b'3').contains(&c) { Some(c - b'0') } else { None };
        Some(XSwarm { src: digit(v[0])?, dst: digit(v[2])?, src_boot: hex16(&v[4..20])?, dst_boot: hex16(&v[21..37])?, counter: hex16(&v[38..54])? })
    }
}

fn hex16(v: &[u8]) -> Option<u64> {
    let mut x: u64 = 0;
    for &c in v {
        let d = match c { b'0'..=b'9' => c - b'0', b'a'..=b'f' => c - b'a' + 10, _ => return None };
        x = x << 4 | u64::from(d);
    }
    Some(x)
}

/// SWM1-Q MAC input (sw_sign_q).
pub fn q_mac_input(run: &[u8; 16], x: &XSwarm, route: Route, body: &[u8]) -> Vec<u8> {
    let path = route.path().as_bytes();
    let mut m = Vec::with_capacity(6 + 16 + 26 + 2 + path.len() + 8 + body.len());
    m.extend_from_slice(crate::headers::SIGN_REQUEST.as_bytes());
    m.extend_from_slice(run);
    m.push(x.src);
    m.push(x.dst);
    m.extend_from_slice(&x.src_boot.to_be_bytes());
    m.extend_from_slice(&x.dst_boot.to_be_bytes());
    m.extend_from_slice(&x.counter.to_be_bytes());
    m.push(route.method_code());
    m.push(path.len() as u8);
    m.extend_from_slice(path);
    m.extend_from_slice(&node_ip(x.dst));
    m.extend_from_slice(&HTTP_PORT.to_be_bytes());
    m.extend_from_slice(&(body.len() as u16).to_be_bytes());
    m.extend_from_slice(body);
    m
}

/// SWM1-R MAC input (sw_sign_r): the SHA-256 of the SWM1-Q input, the status code and the body.
pub fn r_mac_input(qhash: &[u8; 32], code: u16, body: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(6 + 32 + 4 + body.len());
    m.extend_from_slice(crate::headers::SIGN_RESPONSE.as_bytes());
    m.extend_from_slice(qhash);
    m.extend_from_slice(&code.to_be_bytes());
    m.extend_from_slice(&(body.len() as u16).to_be_bytes());
    m.extend_from_slice(body);
    m
}

/// A signed request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// Route.
    pub route: Route,
    /// X-Swarm pair.
    pub x: XSwarm,
    /// Authorization bearer tag text (32 bytes as received; lowercase hex when built here).
    pub tag: [u8; TAG_HEX_LEN],
    /// JSON body (empty for GET).
    pub body: Vec<u8>,
}

impl Request {
    /// Canonical wire text (sw_request). pad > 0 adds spaces after "Connection: close" so that the whole header
    /// block is pad bytes long, as the upstream test's request(pad=...).
    pub fn to_wire(&self, pad: usize) -> Vec<u8> {
        let first = format!("{} {} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close", self.route.method(), self.route.path(), crate::swarm_ip(self.x.dst), HTTP_PORT);
        let mut rest = String::from("\r\n");
        if self.route.is_post() { rest.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", self.body.len())); }
        rest.push_str(&format!("X-Swarm: {}\r\nAuthorization: Bearer ", self.x.value()));
        let mut w = first.into_bytes();
        let used = w.len() + rest.len() + TAG_HEX_LEN + 4;
        if pad > used { w.resize(w.len() + pad - used, b' '); }
        w.extend_from_slice(rest.as_bytes());
        w.extend_from_slice(&self.tag);
        w.extend_from_slice(b"\r\n\r\n");
        w.extend_from_slice(&self.body);
        w
    }
}

/// Request parse outcome other than success.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpError {
    /// More bytes are needed (upstream returns 0 and waits).
    Incomplete,
    /// Refuse with this unsigned error status (400, 413 or 415).
    Status(u16),
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for HttpError {}

struct Cur<'a> { b: &'a [u8], i: usize }
impl Cur<'_> {
    fn lit(&mut self, s: &str) -> Result<(), HttpError> {
        if self.b[self.i..].starts_with(s.as_bytes()) { self.i += s.len(); Ok(()) } else { Err(HttpError::Status(400)) }
    }
    fn peek(&self) -> Option<u8> { self.b.get(self.i).copied() }
    fn take(&mut self, n: usize) -> Result<&[u8], HttpError> {
        if self.i + n > self.b.len() { return Err(HttpError::Status(400)); }
        let s = &self.b[self.i..self.i + n];
        self.i += n;
        Ok(s)
    }
    /// Canonical unsigned decimal: digits only, no leading zero unless the value is 0.
    fn decimal(&mut self, max: u64, over: u16) -> Result<u64, HttpError> {
        let s = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) { self.i += 1; }
        let d = &self.b[s..self.i];
        if d.is_empty() || (d.len() > 1 && d[0] == b'0') { return Err(HttpError::Status(400)); }
        if d.len() > 19 { return Err(HttpError::Status(over)); }
        let v = std::str::from_utf8(d).ok().and_then(|t| t.parse::<u64>().ok()).ok_or(HttpError::Status(over))?;
        if v > max { return Err(HttpError::Status(over)); }
        Ok(v)
    }
}

fn header_end(buf: &[u8]) -> Result<usize, HttpError> {
    if buf.len() > WIRE_MAX { return Err(HttpError::Status(413)); }
    match buf.windows(4).position(|w| w == b"\r\n\r\n") {
        Some(p) if p + 4 > HEADER_MAX => Err(HttpError::Status(413)),
        Some(p) => Ok(p + 4),
        None if buf.len() >= HEADER_MAX => Err(HttpError::Status(413)),
        None => Err(HttpError::Incomplete),
    }
}

/// Parse a request addressed to node me, in the strict v1 order of http.inc sw_dispatch. Authentication
/// (peer, boots, tag, counter) is the caller's job; this only checks the text.
pub fn parse_request(buf: &[u8], me: u8) -> Result<Request, HttpError> {
    let end = header_end(buf)?;
    let mut c = Cur { b: &buf[..end], i: 0 };
    let route = if c.peek() == Some(b'G') {
        c.lit("GET /swarm/")?;
        if c.peek() == Some(b's') { c.lit("status")?; Route::Status } else { c.lit("fault")?; Route::Fault }
    } else {
        c.lit("POST /swarm/")?;
        if c.peek() == Some(b'm') { c.lit("msg")?; Route::Msg } else { c.lit("patch")?; Route::Patch }
    };
    c.lit(" HTTP/1.1\r\nHost: 10.77.0.1")?;
    if c.take(1)?[0] != b'0' + me { return Err(HttpError::Status(400)); }
    c.lit(":8080\r\nConnection: close")?;
    while c.peek() == Some(b' ') { c.i += 1; }
    c.lit("\r\n")?;
    let mut length = 0usize;
    if route.is_post() {
        c.lit("Content-Type: ")?;
        if c.peek() != Some(b'a') { return Err(HttpError::Status(415)); }
        c.lit("application/json\r\nContent-Length: ")?;
        length = c.decimal(MAX_BODY as u64, 413)? as usize;
        c.lit("\r\n")?;
    }
    c.lit("X-Swarm: ")?;
    let x = XSwarm::parse(c.take(X_SWARM_LEN)?).ok_or(HttpError::Status(400))?;
    c.lit("\r\nAuthorization: Bearer ")?;
    let mut tag = [0u8; TAG_HEX_LEN];
    tag.copy_from_slice(c.take(TAG_HEX_LEN)?);
    c.lit("\r\n\r\n")?;
    if c.i != end { return Err(HttpError::Status(400)); }
    match buf.len().cmp(&(end + length)) {
        std::cmp::Ordering::Less => Err(HttpError::Incomplete),
        std::cmp::Ordering::Greater => Err(HttpError::Status(400)),
        std::cmp::Ordering::Equal => Ok(Request { route, x, tag, body: buf[end..].to_vec() }),
    }
}

/// A response as sent or received.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    /// Signed response: status, X-Swarm echoed from the request, X-Swarm-Auth tag text, JSON body.
    Signed {
        /// HTTP status.
        code: u16,
        /// X-Swarm pair of the request.
        x: XSwarm,
        /// X-Swarm-Auth tag text.
        tag: [u8; TAG_HEX_LEN],
        /// JSON body.
        body: Vec<u8>,
    },
    /// Unsigned error ("HTTP/1.1 NNN Error", empty body).
    Error(u16),
}

impl Response {
    /// Wire text (sw_dispatch .reply / .plain).
    pub fn to_wire(&self) -> Vec<u8> {
        match self {
            Response::Signed { code, x, tag, body } => {
                let mut w = format!("HTTP/1.1 {code} Swarm\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\nX-Swarm: {}\r\nX-Swarm-Auth: ", body.len(), x.value()).into_bytes();
                w.extend_from_slice(tag);
                w.extend_from_slice(b"\r\n\r\n");
                w.extend_from_slice(body);
                w
            }
            Response::Error(code) => format!("HTTP/1.1 {code} Error\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").into_bytes(),
        }
    }

    /// Status code.
    pub fn code(&self) -> u16 { match self { Response::Signed { code, .. } | Response::Error(code) => *code } }
}

/// Parse a response to the request with pair x (http.inc sw_response): status <= 599, Content-Length <= 768,
/// the X-Swarm line must equal the request's, exact body length. Unsigned errors parse as [Response::Error].
pub fn parse_response(buf: &[u8], x: &XSwarm) -> Result<Response, HttpError> {
    let end = header_end(buf)?;
    let mut c = Cur { b: &buf[..end], i: 0 };
    c.lit("HTTP/1.1 ")?;
    let code = c.decimal(599, 400)? as u16;
    if c.b[c.i..].starts_with(b" Error\r\n") {
        c.lit(" Error\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")?;
        if c.i != end || buf.len() != end { return Err(HttpError::Status(400)); }
        return Ok(Response::Error(code));
    }
    c.lit(" Swarm\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: ")?;
    let length = c.decimal(MAX_BODY as u64, 400)? as usize;
    c.lit("\r\nX-Swarm: ")?;
    c.lit(&x.value())?;
    c.lit("\r\nX-Swarm-Auth: ")?;
    let mut tag = [0u8; TAG_HEX_LEN];
    tag.copy_from_slice(c.take(TAG_HEX_LEN)?);
    c.lit("\r\n\r\n")?;
    if c.i != end { return Err(HttpError::Status(400)); }
    match buf.len().cmp(&(end + length)) {
        std::cmp::Ordering::Less => Err(HttpError::Incomplete),
        std::cmp::Ordering::Greater => Err(HttpError::Status(400)),
        std::cmp::Ordering::Equal => Ok(Response::Signed { code, x: *x, tag, body: buf[end..].to_vec() }),
    }
}

/// Message receipt body: {"id":N,"queued":true} (messages.inc .receipt).
pub fn receipt(id: u64) -> String { format!("{{\"id\":{id},\"queued\":true}}") }

/// Parse a receipt body exactly (http.inc sw_response, MSG_POST branch).
pub fn parse_receipt(body: &[u8]) -> Option<u64> {
    let s = std::str::from_utf8(body).ok()?;
    let n = s.strip_prefix("{\"id\":")?.strip_suffix(",\"queued\":true}")?;
    if n.is_empty() || (n.len() > 1 && n.starts_with('0')) || !n.bytes().all(|c| c.is_ascii_digit()) { return None; }
    n.parse().ok()
}
