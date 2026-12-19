//! The one simulated link: a local Unix-domain socket "switch" carrying Ethernet frames, framed as upstream
//! tests/live3term/wire.py and tests/swarm_ci.py do on their switch sockets: a 4-byte big-endian length, then a
//! 14..=1522-byte frame. No TCP/UDP ports are opened; the socket file lives in the caller's directory.
//!
//! SwarmHUD addition (not upstream): each client first sends one hello frame (EtherType 0x88b5, local
//! experimental) naming its node id and role, so the switch knows where unicast frames go. A "tap" role receives a
//! copy of every frame (a mirror port), used by the simulation's attacker.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use swarmhud_proto::beacon::node_mac;
use swarmhud_proto::net::{BROADCAST, MAX_FRAME, MIN_FRAME};

/// Hello EtherType (IEEE 802 local experimental).
pub const HELLO_ETHERTYPE: u16 = 0x88b5;
/// Hello magic after the Ethernet header.
pub const HELLO_MAGIC: &[u8; 5] = b"SWHUB";

/// Client role on the switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// A swarm node: receives broadcast frames and unicast frames for its MAC.
    Node,
    /// Mirror port: receives a copy of every frame.
    Tap,
}

/// Link errors.
#[derive(Debug)]
pub enum LinkError {
    /// Socket error.
    Io(io::Error),
    /// A length prefix outside 14..=1522.
    BadLength(usize),
    /// Peer closed the link.
    Closed,
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{self:?}") }
}
impl std::error::Error for LinkError {}
impl From<io::Error> for LinkError {
    fn from(e: io::Error) -> Self { LinkError::Io(e) }
}

/// Length-prefix the frame (refuses sizes the link does not carry).
pub fn encode(frame: &[u8]) -> Result<Vec<u8>, LinkError> {
    if !(MIN_FRAME..=MAX_FRAME).contains(&frame.len()) { return Err(LinkError::BadLength(frame.len())); }
    let mut v = Vec::with_capacity(4 + frame.len());
    v.extend_from_slice(&(frame.len() as u32).to_be_bytes());
    v.extend_from_slice(frame);
    Ok(v)
}

/// Incremental decoder for the length-prefixed stream (handles partial reads).
#[derive(Default)]
pub struct FrameReader { buf: Vec<u8> }

impl FrameReader {
    /// Add received bytes.
    pub fn push(&mut self, data: &[u8]) { self.buf.extend_from_slice(data); }
    /// Next whole frame, None if more bytes are needed, an error on a bad length (the stream is then unusable).
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, LinkError> {
        if self.buf.len() < 4 { return Ok(None); }
        let n = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
        if !(MIN_FRAME..=MAX_FRAME).contains(&n) { return Err(LinkError::BadLength(n)); }
        if self.buf.len() < 4 + n { return Ok(None); }
        let f = self.buf[4..4 + n].to_vec();
        self.buf.drain(..4 + n);
        Ok(Some(f))
    }
}

/// The hello frame for node id and role.
pub fn hello_frame(id: u8, role: Role) -> Vec<u8> {
    let mut f = Vec::with_capacity(20);
    f.extend_from_slice(&BROADCAST);
    f.extend_from_slice(&node_mac(id));
    f.extend_from_slice(&HELLO_ETHERTYPE.to_be_bytes());
    f.extend_from_slice(HELLO_MAGIC);
    f.push(match role { Role::Node => 0, Role::Tap => 1 });
    f
}

fn parse_hello(f: &[u8]) -> Option<(u8, Role)> {
    if f.len() != 20 || f[12..14] != HELLO_ETHERTYPE.to_be_bytes() || &f[14..19] != HELLO_MAGIC { return None; }
    let role = match f[19] { 0 => Role::Node, 1 => Role::Tap, _ => return None };
    Some((f[11], role))
}

/// A client connection to the switch.
pub struct UnixLink { stream: UnixStream, reader: FrameReader }

impl UnixLink {
    /// Connect and say hello.
    pub fn connect(path: &Path, id: u8, role: Role) -> Result<UnixLink, LinkError> {
        let stream = UnixStream::connect(path)?;
        let mut l = UnixLink { stream, reader: FrameReader::default() };
        l.send(&hello_frame(id, role))?;
        Ok(l)
    }
    /// Send one frame.
    pub fn send(&mut self, frame: &[u8]) -> Result<(), LinkError> { self.stream.write_all(&encode(frame)?)?; Ok(()) }
    /// Send raw bytes (tests of the switch's length checks).
    pub fn send_raw(&mut self, bytes: &[u8]) -> Result<(), LinkError> { self.stream.write_all(bytes)?; Ok(()) }
    /// Receive one frame, waiting at most timeout.
    pub fn recv(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, LinkError> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(f) = self.reader.next_frame()? { return Ok(Some(f)); }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() { return Ok(None); }
            self.stream.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
            let mut b = [0u8; 4096];
            match self.stream.read(&mut b) {
                Ok(0) => return Err(LinkError::Closed),
                Ok(n) => self.reader.push(&b[..n]),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return Ok(None),
                Err(e) => return Err(e.into()),
            }
        }
    }
}

/// Switch counters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HubStats {
    /// Clients that said hello.
    pub clients: u64,
    /// Frames received.
    pub frames: u64,
    /// Frame copies delivered.
    pub delivered: u64,
    /// Connections dropped for a bad length prefix or a bad hello.
    pub dropped: u64,
}

/// A message for a port's writer thread.
pub(crate) enum WireMsg {
    /// Bytes to write (shared by every port a frame goes to).
    Data(Arc<[u8]>),
    /// Shut the socket down (after everything queued before it was written).
    Close,
}

/// S5b: every switch port has one writer thread that owns all of its socket writes, fed by a channel. The switch
/// state lock is only held to pick targets and queue bytes, never during a socket write, so a slow or stalled reader
/// can never block forwarding, link events or other ports. Per-port order is kept (one channel per port).
pub(crate) fn spawn_writer(mut out: UnixStream) -> mpsc::Sender<WireMsg> {
    let (tx, rx) = mpsc::channel::<WireMsg>();
    std::thread::spawn(move || {
        for m in rx {
            match m {
                WireMsg::Data(b) => { if out.write_all(&b).is_err() { break; } }
                WireMsg::Close => {
                    // Write side first: that is what the peer sees as EOF (on macOS a later Both can fail once Read is shut).
                    let _ = out.shutdown(Shutdown::Write);
                    let _ = out.shutdown(Shutdown::Both);
                    break;
                }
            }
        }
    });
    tx
}

struct Port { id: u8, role: Role, tx: mpsc::Sender<WireMsg> }

/// Run the switch on listener until every client that connected has gone (after at least one) or idle_limit
/// passes with no clients. Returns the counters.
pub fn run_hub(listener: UnixListener, idle_limit: Duration) -> io::Result<HubStats> {
    let ports: Arc<Mutex<HashMap<usize, Port>>> = Arc::new(Mutex::new(HashMap::new()));
    let stats = Arc::new(Mutex::new(HubStats::default()));
    listener.set_nonblocking(true)?;
    let start = Instant::now();
    let mut next = 0usize;
    let mut threads = Vec::new();
    loop {
        match listener.accept() {
            Ok((s, _)) => {
                s.set_nonblocking(false)?;
                let (ports, stats, key) = (ports.clone(), stats.clone(), next);
                next += 1;
                threads.push(std::thread::spawn(move || serve(key, s, ports, stats)));
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                let live = threads.iter().filter(|t| !t.is_finished()).count();
                if (next > 0 && live == 0) || (next == 0 && start.elapsed() > idle_limit) { break; }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e),
        }
    }
    for t in threads { let _ = t.join(); }
    let s = stats.lock().map(|s| s.clone()).unwrap_or_default();
    Ok(s)
}

fn serve(key: usize, mut s: UnixStream, ports: Arc<Mutex<HashMap<usize, Port>>>, stats: Arc<Mutex<HubStats>>) {
    let mut r = FrameReader::default();
    let mut b = [0u8; 4096];
    let mut me: Option<(u8, Role)> = None;
    'outer: loop {
        let n = match s.read(&mut b) { Ok(0) | Err(_) => break, Ok(n) => n };
        r.push(&b[..n]);
        loop {
            let f = match r.next_frame() {
                Ok(Some(f)) => f,
                Ok(None) => break,
                Err(_) => { if let Ok(mut st) = stats.lock() { st.dropped += 1; } break 'outer; }
            };
            if me.is_none() {
                match (parse_hello(&f), s.try_clone()) {
                    (Some((id, role)), Ok(out)) => {
                        me = Some((id, role));
                        let tx = spawn_writer(out);
                        if let Ok(mut p) = ports.lock() { p.insert(key, Port { id, role, tx }); }
                        if let Ok(mut st) = stats.lock() { st.clients += 1; }
                        continue;
                    }
                    _ => { if let Ok(mut st) = stats.lock() { st.dropped += 1; } break 'outer; }
                }
            }
            let wire: Arc<[u8]> = match encode(&f) { Ok(w) => w.into(), Err(_) => continue };
            let dst = &f[0..6];
            let mut sent = 0;
            // Only queue under the lock; the writer threads do the socket writes.
            if let Ok(p) = ports.lock() {
                for (k, port) in p.iter() {
                    if *k == key { continue; }
                    let to_node = port.role == Role::Node && (dst == BROADCAST || dst == node_mac(port.id));
                    if (to_node || port.role == Role::Tap) && port.tx.send(WireMsg::Data(wire.clone())).is_ok() { sent += 1; }
                }
            }
            if let Ok(mut st) = stats.lock() { st.frames += 1; st.delivered += sent; }
        }
    }
    if let Ok(mut p) = ports.lock() { if let Some(port) = p.remove(&key) { let _ = port.tx.send(WireMsg::Close); } }
}
