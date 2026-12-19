//! S7 message texts. Every one travels as the text of a signed SWM1-Q message (POST /swarm/msg, at most 192 bytes
//! of printable ASCII), so the SWM1 HMAC, the counter replay guard and the message-id ledger of S4 cover all of them.
//!
//! | text | kind | from -> to |
//! |---|---|---|
//! | SOS tps_bar fail=F/T bank=B gen=G crc=C src=S vec=x:want:got,.. (5 failing vectors) | sos (incident 1) | 3 -> 1 |
//! | PATCH i/n `<base64 chunk>`  (SignedModule = wasm \|\| witness(32) \|\| mac(32)) | note | 1 -> 3 |
//! | WITNESS i/n `<base64 chunk>`  (the module now active, as installed) | note | 3 -> 2 |
//! | CLAIM bank=B gen=G crc=C witness=`<sha256 hex>` | note | 3 -> 2 |
//! | VERDICT AGREE gen=G crc=C fwd=2501 rev=2501  /  VERDICT DISAGREE gen=G reason=R | note | 2 -> 3 |
//! | ROLLBACK bank=B gen=G crc=C reason=R | note | 3 -> 2 |
//! | RESULT HEALED/ROLLBACK/REFUSED bank=B gen=G crc=C detail=D | result (incident 1) | 3 -> 1 |

use swarmhud_repair::SignedModule;

/// Incident number of the tps_bar demo (messages.inc: sos/result carry incident 1).
pub const INCIDENT: u64 = 1;
/// Base64 characters per PATCH/WITNESS chunk (header + chunk stays under the 192-byte text limit).
pub const CHUNK: usize = 160;

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding.
pub fn b64(data: &[u8]) -> String {
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() { s.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char); } else { s.push('='); }
        }
    }
    s
}

/// Strict base64 decode (padding required, no whitespace).
pub fn unb64(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if !b.len().is_multiple_of(4) { return None; }
    let val = |c: u8| B64.iter().position(|&x| x == c).map(|v| v as u32);
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    for (k, q) in b.chunks(4).enumerate() {
        let last = k == b.len() / 4 - 1;
        let pad = q.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) { return None; }
        let mut n = 0u32;
        for (i, &c) in q.iter().enumerate() { n |= if i < 4 - pad { val(c)? } else { 0 } << (18 - 6 * i); }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    Some(out)
}

/// SignedModule as bytes: wasm || witness || mac.
pub fn pack(m: &SignedModule) -> Vec<u8> {
    let mut v = m.wasm.clone();
    v.extend_from_slice(&m.witness);
    v.extend_from_slice(&m.mac);
    v
}

/// Inverse of [pack].
pub fn unpack(b: &[u8]) -> Option<SignedModule> {
    if b.len() < 64 { return None; }
    let n = b.len() - 64;
    Some(SignedModule { wasm: b[..n].to_vec(), witness: b[n..n + 32].try_into().ok()?, mac: b[n + 32..].try_into().ok()? })
}

/// Split a packed module into "TAG i/n chunk" texts.
pub fn chunks(tag: &str, m: &SignedModule) -> Vec<String> {
    let s = b64(&pack(m));
    let parts: Vec<&str> = s.as_bytes().chunks(CHUNK).map(|c| std::str::from_utf8(c).unwrap_or("")).collect();
    let n = parts.len();
    parts.iter().enumerate().map(|(i, p)| format!("{tag} {}/{n} {p}", i + 1)).collect()
}

/// Reassembles PATCH or WITNESS chunks (in order; a restart at 1/n drops a partial module).
#[derive(Clone, Debug, Default)]
pub struct Reassembly { parts: Vec<String>, total: usize }

impl Reassembly {
    /// Feed one chunk; returns the module once complete.
    pub fn push(&mut self, part: usize, total: usize, data: &str) -> Option<Option<SignedModule>> {
        if part == 1 { self.parts.clear(); self.total = total; }
        if total != self.total || part != self.parts.len() + 1 { self.parts.clear(); self.total = 0; return Some(None); }
        self.parts.push(data.to_string());
        if self.parts.len() < total { return None; }
        let all = std::mem::take(&mut self.parts).concat();
        self.total = 0;
        Some(unb64(&all).and_then(|b| unpack(&b)))
    }
}

/// A parsed S7 text (field meanings: see the table at the top of this module).
#[allow(missing_docs)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Owner -> Doctor.
    Sos { fail: u32, total: u32, bank: String, gen: u64, crc: u32, src: String, vectors: Vec<(u32, u32, u32)> },
    /// Doctor -> Owner chunk.
    Patch { part: usize, total: usize, data: String },
    /// Owner -> Witness chunk.
    Witness { part: usize, total: usize, data: String },
    /// Owner -> Witness: what the Owner says is now active.
    Claim { bank: String, gen: u64, crc: u32, witness: String },
    /// Witness -> Owner.
    Verdict { agree: bool, gen: u64, crc: Option<u32>, detail: String },
    /// Owner -> Witness after a rollback.
    Rollback { bank: String, gen: u64, crc: u32, reason: String },
    /// Owner -> Doctor.
    Result { state: String, bank: String, gen: u64, crc: u32, detail: String },
}

fn kv<'a>(words: &[&'a str], k: &str) -> Option<&'a str> { words.iter().find_map(|w| w.strip_prefix(k)?.strip_prefix('=')) }
fn hex32(s: &str) -> Option<u32> { if s.len() == 8 { u32::from_str_radix(s, 16).ok() } else { None } }
fn frac(s: &str) -> Option<(usize, usize)> { let (a, b) = s.split_once('/')?; Some((a.parse().ok()?, b.parse().ok()?)) }

impl Msg {
    /// Wire text.
    pub fn text(&self) -> String {
        match self {
            Msg::Sos { fail, total, bank, gen, crc, src, vectors } => {
                let v: Vec<String> = vectors.iter().map(|(x, w, g)| format!("{x}:{w}:{g}")).collect();
                format!("SOS tps_bar fail={fail}/{total} bank={bank} gen={gen} crc={crc:08x} src={src} vec={}", v.join(","))
            }
            Msg::Patch { part, total, data } => format!("PATCH {part}/{total} {data}"),
            Msg::Witness { part, total, data } => format!("WITNESS {part}/{total} {data}"),
            Msg::Claim { bank, gen, crc, witness } => format!("CLAIM bank={bank} gen={gen} crc={crc:08x} witness={witness}"),
            Msg::Verdict { agree: true, gen, crc, detail } => format!("VERDICT AGREE gen={gen} crc={:08x} {detail}", crc.unwrap_or(0)),
            Msg::Verdict { agree: false, gen, detail, .. } => format!("VERDICT DISAGREE gen={gen} reason={detail}"),
            Msg::Rollback { bank, gen, crc, reason } => format!("ROLLBACK bank={bank} gen={gen} crc={crc:08x} reason={reason}"),
            Msg::Result { state, bank, gen, crc, detail } => format!("RESULT {state} bank={bank} gen={gen} crc={crc:08x} detail={detail}"),
        }
    }

    /// Strict-enough parse of a received text (None = not an S7 text).
    pub fn parse(t: &str) -> Option<Msg> {
        let w: Vec<&str> = t.split(' ').collect();
        match *w.first()? {
            "SOS" => {
                let (fail, total) = frac(kv(&w, "fail")?)?;
                let vectors = kv(&w, "vec")?.split(',').map(|v| {
                    let p: Vec<u32> = v.split(':').filter_map(|n| n.parse().ok()).collect();
                    (p.len() == 3).then(|| (p[0], p[1], p[2]))
                }).collect::<Option<Vec<_>>>()?;
                Some(Msg::Sos { fail: fail as u32, total: total as u32, bank: kv(&w, "bank")?.into(), gen: kv(&w, "gen")?.parse().ok()?,
                    crc: hex32(kv(&w, "crc")?)?, src: kv(&w, "src")?.into(), vectors })
            }
            "PATCH" | "WITNESS" if w.len() == 3 => {
                let (part, total) = frac(w[1])?;
                if part == 0 || part > total { return None; }
                let data = w[2].to_string();
                Some(if w[0] == "PATCH" { Msg::Patch { part, total, data } } else { Msg::Witness { part, total, data } })
            }
            "CLAIM" => Some(Msg::Claim { bank: kv(&w, "bank")?.into(), gen: kv(&w, "gen")?.parse().ok()?, crc: hex32(kv(&w, "crc")?)?, witness: kv(&w, "witness")?.into() }),
            "VERDICT" => match *w.get(1)? {
                "AGREE" => Some(Msg::Verdict { agree: true, gen: kv(&w, "gen")?.parse().ok()?, crc: Some(hex32(kv(&w, "crc")?)?), detail: w[4..].join(" ") }),
                "DISAGREE" => Some(Msg::Verdict { agree: false, gen: kv(&w, "gen")?.parse().ok()?, crc: None, detail: kv(&w, "reason")?.into() }),
                _ => None,
            },
            "ROLLBACK" => Some(Msg::Rollback { bank: kv(&w, "bank")?.into(), gen: kv(&w, "gen")?.parse().ok()?, crc: hex32(kv(&w, "crc")?)?, reason: kv(&w, "reason")?.into() }),
            "RESULT" => Some(Msg::Result { state: w.get(1)?.to_string(), bank: kv(&w, "bank")?.into(), gen: kv(&w, "gen")?.parse().ok()?, crc: hex32(kv(&w, "crc")?)?, detail: kv(&w, "detail")?.into() }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn base64_round_trip() {
        for n in 0..70usize {
            let d: Vec<u8> = (0..n as u8).map(|i| i.wrapping_mul(37)).collect();
            assert_eq!(unb64(&b64(&d)).unwrap(), d);
        }
        assert_eq!(b64(b"foobar"), "Zm9vYmFy");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert!(unb64("Zm8").is_none() && unb64("Z=8=").is_none());
    }
    #[test]
    fn texts_round_trip_and_fit() {
        let m = SignedModule { wasm: swarmhud_repair::fixtures::CANONICAL_WASM.to_vec(), witness: [7; 32], mac: [9; 32] };
        let c = chunks("PATCH", &m);
        assert_eq!(c.len(), 1);
        assert!(c[0].len() <= 192, "{}", c[0].len());
        let Some(Msg::Patch { part, total, data }) = Msg::parse(&c[0]) else { panic!() };
        assert_eq!(Reassembly::default().push(part, total, &data), Some(Some(m)));
        let msgs = [
            Msg::Sos { fail: 2475, total: 2501, bank: "A".into(), gen: 1, crc: 0xdeadbeef, src: "x/2500*100".into(), vectors: vec![(25, 1, 0), (100, 4, 0), (1250, 50, 0), (2000, 80, 0), (2499, 99, 0)] },
            Msg::Claim { bank: "B".into(), gen: 2, crc: 0xaddd3577, witness: "ab".repeat(32) },
            Msg::Verdict { agree: true, gen: 2, crc: Some(0xaddd3577), detail: "fwd=2501 rev=2501".into() },
            Msg::Verdict { agree: false, gen: 2, crc: None, detail: "witness".into() },
            Msg::Rollback { bank: "A".into(), gen: 3, crc: 1, reason: "witness".into() },
            Msg::Result { state: "HEALED".into(), bank: "B".into(), gen: 2, crc: 2, detail: "witness-agree".into() },
        ];
        for m in msgs { let t = m.text(); assert!(t.len() <= 192, "{t}"); assert_eq!(Msg::parse(&t), Some(m)); }
    }
}
