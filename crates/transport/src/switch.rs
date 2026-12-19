//! S5: a controllable switch for one simulated link kind (one Unix-domain socket per link: tb, eth, wifi).
//!
//! Same framing and forwarding as [crate::link::run_hub], plus a schedule of link events, all simulated (no real
//! interface is touched):
//! - down: every node port is closed (carrier loss) and new node connections are refused until up;
//! - blackhole: frames are silently dropped, connections stay open (only the beacon timeout can notice);
//! - cut: the next signed request crossing the switch is delivered only half-way (dropped mid-frame), then down;
//! - up: normal forwarding; quit: stop.
//!
//! A node port is only live after the switch acknowledges its hello (a hello frame with role byte 2), so a refused
//! connection never looks like carrier.
//!
//! S5b: the state lock is never held during a socket write. Each port's writes (hello ack, frames, the half frame of
//! a cut, the final shutdown) are queued under the lock to that port's writer thread (`link::spawn_writer`),
//! which writes with no lock held. Link events from the schedule therefore apply on time even when a reader stalls.

use crate::link::{encode, hello_frame, spawn_writer, FrameReader, HubStats, Role, WireMsg, HELLO_ETHERTYPE, HELLO_MAGIC};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use swarmhud_proto::beacon::node_mac;
use swarmhud_proto::net::BROADCAST;
use swarmhud_proto::HTTP_PORT;

/// A scheduled link event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ctl {
    /// Normal forwarding.
    Up,
    /// Close node ports and refuse new ones.
    Down,
    /// Drop every frame silently.
    Blackhole,
    /// Cut the next request mid-frame, then down.
    Cut,
    /// Stop the switch.
    Quit,
}

impl Ctl {
    /// Parse "up", "down", "blackhole", "cut", "quit".
    pub fn parse(s: &str) -> Option<Ctl> {
        Some(match s { "up" => Ctl::Up, "down" => Ctl::Down, "blackhole" => Ctl::Blackhole, "cut" => Ctl::Cut, "quit" => Ctl::Quit, _ => return None })
    }
    /// Name.
    pub fn as_str(self) -> &'static str {
        match self { Ctl::Up => "up", Ctl::Down => "down", Ctl::Blackhole => "blackhole", Ctl::Cut => "cut", Ctl::Quit => "quit" }
    }
}

/// Parse a schedule "2000:cut,3500:up,..." (milliseconds after t0).
pub fn parse_schedule(s: &str) -> Option<Vec<(u64, Ctl)>> {
    if s.is_empty() || s == "-" { return Some(Vec::new()); }
    s.split(',').map(|e| { let (t, c) = e.split_once(':')?; Some((t.parse().ok()?, Ctl::parse(c)?)) }).collect()
}

/// Wall clock in ms since the Unix epoch (shared by the simulation's processes on one Mac).
pub fn epoch_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

/// The hello acknowledgement the switch sends to an accepted port.
pub fn ack_frame(id: u8) -> Vec<u8> {
    let mut f = hello_frame(id, Role::Node);
    f[19] = 2;
    f
}

fn hello_of(f: &[u8]) -> Option<(u8, u8)> {
    (f.len() == 20 && f[12..14] == HELLO_ETHERTYPE.to_be_bytes() && &f[14..19] == HELLO_MAGIC).then(|| (f[11], f[19]))
}

/// Connect a node port: hello, then wait for the acknowledgement. Err when refused (link down).
pub fn connect_node(path: &Path, id: u8, wait: Duration) -> io::Result<(UnixStream, FrameReader)> {
    let mut s = UnixStream::connect(path)?;
    s.write_all(&encode(&hello_frame(id, Role::Node)).map_err(|e| io::Error::other(e.to_string()))?)?;
    s.set_read_timeout(Some(wait))?;
    let mut r = FrameReader::default();
    let mut b = [0u8; 2048];
    let deadline = Instant::now() + wait;
    loop {
        if let Some(f) = r.next_frame().map_err(|e| io::Error::other(e.to_string()))? {
            if hello_of(&f) == Some((id, 2)) { s.set_read_timeout(None)?; return Ok((s, r)); }
            return Err(io::Error::other("unexpected frame before hello ack"));
        }
        if Instant::now() > deadline { return Err(io::Error::new(io::ErrorKind::TimedOut, "no hello ack")); }
        match s.read(&mut b) {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::ConnectionRefused, "switch refused (link down)")),
            Ok(n) => r.push(&b[..n]),
            Err(e) => return Err(e),
        }
    }
}

fn is_request(f: &[u8]) -> bool {
    f.len() >= 54 && f[12..14] == [0x08, 0x00] && f[23] == 6 && f[36..38] == HTTP_PORT.to_be_bytes() && f[0..6] != BROADCAST
}

/// A live port: its writer channel, plus a socket handle used only for a forced shutdown at quit (never written).
struct Port { id: u8, role: Role, tx: mpsc::Sender<WireMsg>, sock: UnixStream }

struct State { ports: HashMap<usize, Port>, closing: Vec<UnixStream>, mode: Ctl, stats: HubStats, dropped_frames: u64, log: Vec<String>, quit: bool }

/// Counters and the event log of a switch run.
#[derive(Clone, Debug, Default)]
pub struct SwitchReport {
    /// Forwarding counters.
    pub stats: HubStats,
    /// Frames dropped while down or blackholed (or cut).
    pub dropped_frames: u64,
    /// "rel_ms EVENT ..." lines (rel to t0); a command applied late logs "(scheduled X, N ms late)".
    pub log: Vec<String>,
}

fn force_close(s: &UnixStream) {
    let _ = s.shutdown(std::net::Shutdown::Write);
    let _ = s.shutdown(std::net::Shutdown::Both);
}

fn go_down(st: &mut State) {
    let keys: Vec<usize> = st.ports.iter().filter(|(_, p)| p.role == Role::Node).map(|(k, _)| *k).collect();
    for k in keys {
        if let Some(p) = st.ports.remove(&k) {
            // Stop reading at once; the writer delivers what was queued before (a cut's half frame), then closes.
            let _ = p.sock.shutdown(std::net::Shutdown::Read);
            let _ = p.tx.send(WireMsg::Close);
            st.closing.push(p.sock);
        }
    }
}

/// Run a switch on listener with a schedule relative to t0 (epoch ms). Returns when Quit is applied.
pub fn run_switch(listener: UnixListener, t0: u64, schedule: Vec<(u64, Ctl)>) -> io::Result<SwitchReport> {
    let st = Arc::new(Mutex::new(State { ports: HashMap::new(), closing: Vec::new(), mode: Ctl::Up, stats: HubStats::default(), dropped_frames: 0, log: Vec::new(), quit: false }));
    let sched = {
        let st = st.clone();
        std::thread::spawn(move || {
            for (at, c) in schedule {
                let now = epoch_ms();
                if t0 + at > now { std::thread::sleep(Duration::from_millis(t0 + at - now)); }
                if let Ok(mut s) = st.lock() {
                    let rel = epoch_ms().saturating_sub(t0);
                    let late = rel.saturating_sub(at);
                    if late > 0 { s.log.push(format!("{rel} CTL {} (scheduled {at}, applied {late} ms late)", c.as_str())); } else { s.log.push(format!("{rel} CTL {}", c.as_str())); }
                    match c {
                        Ctl::Down => { s.mode = Ctl::Down; go_down(&mut s); }
                        Ctl::Quit => {
                            // Forced stop: shut every socket (live or still draining), so no thread stays blocked.
                            s.quit = true;
                            for (_, p) in s.ports.drain().collect::<Vec<_>>() { force_close(&p.sock); let _ = p.tx.send(WireMsg::Close); }
                            for c in s.closing.drain(..) { force_close(&c); }
                        }
                        other => s.mode = other,
                    }
                }
            }
        })
    };
    listener.set_nonblocking(true)?;
    let mut next = 0usize;
    let mut threads = Vec::new();
    loop {
        if st.lock().map(|s| s.quit).unwrap_or(true) { break; }
        match listener.accept() {
            Ok((s, _)) => {
                s.set_nonblocking(false)?;
                let (st2, key) = (st.clone(), next);
                next += 1;
                threads.push(std::thread::spawn(move || serve(key, s, st2, t0)));
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(2)),
            Err(e) => return Err(e),
        }
    }
    let _ = sched.join();
    for t in threads { let _ = t.join(); }
    let s = st.lock().map_err(|_| io::Error::other("switch state poisoned"))?;
    Ok(SwitchReport { stats: s.stats.clone(), dropped_frames: s.dropped_frames, log: s.log.clone() })
}

fn serve(key: usize, mut s: UnixStream, st: Arc<Mutex<State>>, t0: u64) {
    let mut r = FrameReader::default();
    let mut b = [0u8; 4096];
    let mut hello = false;
    'outer: loop {
        let n = match s.read(&mut b) { Ok(0) | Err(_) => break, Ok(n) => n };
        r.push(&b[..n]);
        loop {
            let f = match r.next_frame() {
                Ok(Some(f)) => f,
                Ok(None) => break,
                Err(_) => { if let Ok(mut x) = st.lock() { x.stats.dropped += 1; } break 'outer; }
            };
            let Ok(mut x) = st.lock() else { break 'outer };
            if !hello {
                let Some((id, role)) = hello_of(&f) else { x.stats.dropped += 1; break 'outer };
                let role = match role { 0 => Role::Node, 1 => Role::Tap, _ => break 'outer };
                if role == Role::Node && (x.mode == Ctl::Down || x.quit) { break 'outer; }
                let (Ok(out), Ok(sock)) = (s.try_clone(), s.try_clone()) else { break 'outer };
                let Ok(ack) = encode(&ack_frame(id)) else { break 'outer };
                let tx = spawn_writer(out);
                if tx.send(WireMsg::Data(ack.into())).is_err() { break 'outer; }
                x.ports.insert(key, Port { id, role, tx, sock });
                x.stats.clients += 1;
                hello = true;
                continue;
            }
            x.stats.frames += 1;
            if !x.ports.contains_key(&key) || matches!(x.mode, Ctl::Down | Ctl::Blackhole) { x.dropped_frames += 1; continue; }
            let Ok(wire) = encode(&f) else { continue };
            let full: Arc<[u8]> = wire.clone().into();
            let cut = x.mode == Ctl::Cut && is_request(&f);
            let dst = f[0..6].to_vec();
            let mut sent = 0;
            // Queue only (no socket write under the lock); a cut queues half the frame, then go_down queues Close.
            for (k, port) in x.ports.iter() {
                if *k == key { continue; }
                let to_node = port.role == Role::Node && (dst == BROADCAST || dst == node_mac(port.id));
                if !(to_node || port.role == Role::Tap) { continue; }
                let bytes: Arc<[u8]> = if cut && to_node { wire[..4 + f.len() / 2].into() } else { full.clone() };
                if port.tx.send(WireMsg::Data(bytes)).is_ok() { sent += 1; }
            }
            x.stats.delivered += sent;
            if cut {
                let rel = epoch_ms().saturating_sub(t0);
                x.log.push(format!("{rel} CUT request src={} dst={} delivered half of {} bytes, link down", f[11], f[5], f.len()));
                x.dropped_frames += 1;
                x.mode = Ctl::Down;
                go_down(&mut x);
            }
        }
    }
    if let Ok(mut x) = st.lock() { if let Some(p) = x.ports.remove(&key) { let _ = p.tx.send(WireMsg::Close); } }
}
