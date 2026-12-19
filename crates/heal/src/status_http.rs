//! GET /swarm/status on a loopback-only HTTP/1.1 listener (127.0.0.1, ephemeral port), plus an allowlist-gated
//! variant (`serve_allowed`) for S10 fleet nodes serving enrolled peers over Thunderbolt Bridge / Ethernet / Wi-Fi.
//! Read-only: anything other than "GET /swarm/status" gets 404 (405 for other methods); one request per connection; no CORS headers.

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Bind 127.0.0.1:0 (never another address).
pub fn bind_loopback() -> std::io::Result<TcpListener> {
    let l = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
    if !l.local_addr()?.ip().is_loopback() { return Err(std::io::Error::other("not loopback")); }
    Ok(l)
}

/// True when a connecting peer IP is loopback or explicitly listed in the enrolled-peer allowlist.
pub fn is_peer_allowed(ip: IpAddr, allowed: &BTreeSet<IpAddr>) -> bool {
    ip.is_loopback() || allowed.contains(&ip)
}

/// Handle one accepted TCP stream under the enrolled-peer allowlist policy.
/// Returns true iff `peer_ip` was allowed and an HTTP response was written; disallowed peers are dropped immediately.
pub fn handle_peer(s: TcpStream, peer_ip: IpAddr, allowed: &BTreeSet<IpAddr>, body: &Mutex<String>) -> bool {
    if !is_peer_allowed(peer_ip, allowed) { return false; }
    let b = body.lock().map(|b| b.clone()).unwrap_or_default();
    answer(s, &b).is_ok()
}

/// Serve the shared body until stop is set (accept polls every 20 ms). Loopback-only (S9 / simulator).
pub fn serve(l: TcpListener, body: Arc<Mutex<String>>, stop: Arc<AtomicBool>) -> std::io::Result<u64> {
    l.set_nonblocking(true)?;
    let mut served = 0;
    while !stop.load(Ordering::Relaxed) {
        match l.accept() {
            Ok((s, peer)) => {
                if !peer.ip().is_loopback() { continue; }
                let b = body.lock().map(|b| b.clone()).unwrap_or_default();
                if answer(s, &b).is_ok() { served += 1; }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    Ok(served)
}

/// Serve the shared body to loopback and any peer IP in `allowed` until stop is set (accept polls every 20 ms).
/// Connections from any other IP are dropped without a response.
pub fn serve_allowed(
    l: TcpListener,
    allowed: Arc<BTreeSet<IpAddr>>,
    body: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
) -> std::io::Result<u64> {
    l.set_nonblocking(true)?;
    let mut served = 0;
    while !stop.load(Ordering::Relaxed) {
        match l.accept() {
            Ok((s, peer)) => {
                if handle_peer(s, peer.ip(), &allowed, &body) { served += 1; }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    Ok(served)
}

fn answer(mut s: TcpStream, body: &str) -> std::io::Result<()> {
    s.set_nonblocking(false)?;
    s.set_read_timeout(Some(Duration::from_millis(500)))?;
    let mut buf = [0u8; 1024];
    let mut n = 0;
    while n < buf.len() {
        let k = s.read(&mut buf[n..])?;
        if k == 0 { break; }
        n += k;
        if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") { break; }
    }
    let req = String::from_utf8_lossy(&buf[..n]);
    let line = req.lines().next().unwrap_or("");
    let (code, text, b) = if line.starts_with("GET /swarm/status ") { (200, "OK", body) }
        else if line.starts_with("GET ") { (404, "Not Found", "{}") } else { (405, "Method Not Allowed", "{}") };
    let resp = format!("HTTP/1.1 {code} {text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
    s.write_all(resp.as_bytes())
}

/// Client side (for the sim orchestrator and tests): GET a path from 127.0.0.1:port; returns (status code, body).
pub fn get(port: u16, path: &str) -> std::io::Result<(u16, String)> {
    let mut s = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(500))?;
    s.set_read_timeout(Some(Duration::from_millis(1000)))?;
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")?;
    let mut r = String::new();
    s.read_to_string(&mut r)?;
    let code = r.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let body = r.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
    Ok((code, body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv6Addr;

    fn http_roundtrip(peer_ip: IpAddr, allowed: &BTreeSet<IpAddr>, payload: &str) -> (bool, u16, String) {
        let l = bind_loopback().expect("bind loopback");
        let port = l.local_addr().unwrap().port();
        let allowed_c = allowed.clone();
        let body = Arc::new(Mutex::new(payload.to_string()));
        let b = body.clone();
        let h = std::thread::spawn(move || {
            let (s, _) = l.accept().expect("accept");
            handle_peer(s, peer_ip, &allowed_c, &b)
        });
        let mut c = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(500)).unwrap();
        c.set_read_timeout(Some(Duration::from_millis(1000))).unwrap();
        let _ = write!(c, "GET /swarm/status HTTP/1.1\r\nHost: swarmhud\r\nConnection: close\r\n\r\n");
        let mut raw = Vec::new();
        let _ = c.read_to_end(&mut raw);
        let served = h.join().unwrap();
        let txt = String::from_utf8_lossy(&raw).to_string();
        let code = txt.split(' ').nth(1).and_then(|x| x.parse().ok()).unwrap_or(0);
        let resp_body = txt.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
        (served, code, resp_body)
    }

    #[test]
    fn is_peer_allowed_checks_loopback_and_allowlist() {
        let mut allowed = BTreeSet::new();
        for ip in ["198.51.100.2", "198.51.100.4", "198.51.100.3", "192.0.2.45"] {
            allowed.insert(ip.parse::<IpAddr>().unwrap());
        }
        assert!(is_peer_allowed(IpAddr::V4(Ipv4Addr::LOCALHOST), &BTreeSet::new()));
        assert!(is_peer_allowed(IpAddr::V6(Ipv6Addr::LOCALHOST), &BTreeSet::new()));
        assert!(is_peer_allowed("198.51.100.2".parse().unwrap(), &allowed));
        assert!(is_peer_allowed("198.51.100.4".parse().unwrap(), &allowed));
        assert!(is_peer_allowed("198.51.100.3".parse().unwrap(), &allowed));
        assert!(is_peer_allowed("192.0.2.45".parse().unwrap(), &allowed));
        assert!(!is_peer_allowed("192.0.2.99".parse().unwrap(), &allowed));
        assert!(!is_peer_allowed("10.0.0.5".parse().unwrap(), &allowed));
    }

    #[test]
    fn non_loopback_enrolled_peers_get_200_and_disallowed_peers_are_dropped() {
        let payload = r#"{"swarm_status":{"host":"alphapro","boot":"1"},"sig":"0123456789abcdef"}"#;
        let mut allowed = BTreeSet::new();
        for ip in ["198.51.100.2", "198.51.100.4", "198.51.100.3", "192.0.2.45"] {
            allowed.insert(ip.parse::<IpAddr>().unwrap());
        }

        // Enrolled non-loopback fleet IPs (TB4 + LAN) -> HTTP 200 with full signed JSON body.
        for ip in ["198.51.100.2", "198.51.100.4", "198.51.100.3", "192.0.2.45"] {
            let (served, code, got) = http_roundtrip(ip.parse().unwrap(), &allowed, payload);
            assert!(served, "enrolled peer {ip} must be served");
            assert_eq!(code, 200, "enrolled peer {ip} must get HTTP 200");
            assert_eq!(got, payload);
        }

        // Disallowed non-loopback IP -> dropped immediately (0 bytes / reset, served=false).
        for bad in ["192.0.2.99", "169.254.9.9", "10.0.0.5"] {
            let (served, code, got) = http_roundtrip(bad.parse().unwrap(), &allowed, payload);
            assert!(!served, "disallowed peer {bad} must be dropped");
            assert_eq!(code, 0);
            assert!(got.is_empty());
        }

        // Empty allowlist (loopback-only policy, reproducing Pass 10 real-Mac bug): non-loopback dropped, loopback served.
        let empty = BTreeSet::new();
        let (served, code, got) = http_roundtrip("198.51.100.2".parse().unwrap(), &empty, payload);
        assert!(!served); assert_eq!(code, 0); assert!(got.is_empty());
        let (served, code, got) = http_roundtrip(IpAddr::V4(Ipv4Addr::LOCALHOST), &empty, payload);
        assert!(served); assert_eq!(code, 200); assert_eq!(got, payload);
    }

    #[test]
    fn serve_allowed_serves_real_tcp_and_stops_cleanly() {
        let l = bind_loopback().expect("bind loopback");
        let port = l.local_addr().unwrap().port();
        let payload = r#"{"swarm_status":{"host":"airhub"},"sig":"abcd"}"#.to_string();
        let mut allowed = BTreeSet::new();
        allowed.insert("198.51.100.2".parse().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let body = Arc::new(Mutex::new(payload.clone()));
        let st = stop.clone();
        let h = std::thread::spawn(move || serve_allowed(l, Arc::new(allowed), body, st).unwrap());
        let (code, got) = get(port, "/swarm/status").unwrap();
        assert_eq!(code, 200);
        assert_eq!(got, payload);
        let (code404, _) = get(port, "/other").unwrap();
        assert_eq!(code404, 404);
        stop.store(true, Ordering::Relaxed);
        assert_eq!(h.join().unwrap(), 2);
    }
}
