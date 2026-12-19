//! Fixed-size, hash-chained audit log (no secrets: every field is redacted and length-limited).

use std::collections::VecDeque;
use swarmhud_signing::sha::{hex, sha256};

const FIELD_MAX: usize = 160;

/// What to record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditRecord {
    /// Time, ms.
    pub time_ms: u64,
    /// Source host.
    pub src: String,
    /// Target host.
    pub dst: String,
    /// Action name.
    pub action: String,
    /// Args (redacted).
    pub args: String,
    /// accepted / `refused:<reason>` / replay / expired / not opted in / sent / receipt / unknown / offline.
    pub decision: String,
    /// Result text.
    pub result: String,
    /// Receipt id ("-" when none).
    pub receipt_id: String,
    /// Link used ("-" when none).
    pub link: String,
}

/// One chained entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEntry {
    /// Sequence number (never reused, survives rotation).
    pub seq: u64,
    /// The record (sanitised).
    pub rec: AuditRecord,
    /// Hash of the previous entry (zeros for the first ever).
    pub prev_hash: [u8; 32],
    /// Hash of this entry.
    pub entry_hash: [u8; 32],
}

fn field(s: &str) -> String { crate::redact(s).replace('\0', " ").chars().take(FIELD_MAX).collect() }

fn entry_hash(seq: u64, r: &AuditRecord, prev: &[u8; 32]) -> [u8; 32] {
    let mut m = b"swarmhud-s10-audit\0".to_vec();
    m.extend_from_slice(prev);
    m.extend_from_slice(&seq.to_be_bytes());
    m.extend_from_slice(&r.time_ms.to_be_bytes());
    for f in [&r.src, &r.dst, &r.action, &r.args, &r.decision, &r.result, &r.receipt_id, &r.link] { m.extend_from_slice(f.as_bytes()); m.push(0); }
    sha256(&m)
}

/// The log.
#[derive(Clone, Debug)]
pub struct AuditLog {
    cap: usize,
    entries: VecDeque<AuditEntry>,
    next_seq: u64,
    head: [u8; 32],
    /// Entries rotated out.
    pub dropped: u64,
}

impl AuditLog {
    /// Empty log holding at most cap entries.
    pub fn new(cap: usize) -> AuditLog { AuditLog { cap: cap.max(1), entries: VecDeque::new(), next_seq: 1, head: [0; 32], dropped: 0 } }
    /// Append (oldest entry rotates out when full).
    pub fn append(&mut self, r: AuditRecord) -> &AuditEntry {
        let rec = AuditRecord { time_ms: r.time_ms, src: field(&r.src), dst: field(&r.dst), action: field(&r.action), args: field(&r.args),
            decision: field(&r.decision), result: field(&r.result), receipt_id: field(&r.receipt_id), link: field(&r.link) };
        let seq = self.next_seq; self.next_seq += 1;
        let h = entry_hash(seq, &rec, &self.head);
        if self.entries.len() == self.cap { self.entries.pop_front(); self.dropped += 1; }
        self.entries.push_back(AuditEntry { seq, rec, prev_hash: self.head, entry_hash: h });
        self.head = h;
        self.entries.back().expect("just pushed")
    }
    /// Entries, oldest first.
    pub fn entries(&self) -> impl Iterator<Item = &AuditEntry> { self.entries.iter() }
    /// Number of entries held.
    pub fn len(&self) -> usize { self.entries.len() }
    /// No entries.
    pub fn is_empty(&self) -> bool { self.entries.is_empty() }
    /// Capacity.
    pub fn capacity(&self) -> usize { self.cap }
    /// Hash of the newest entry.
    pub fn head(&self) -> [u8; 32] { self.head }
    /// Check every link and hash; Err(seq) names the first bad entry.
    pub fn verify_chain(&self) -> Result<(), u64> {
        let mut prev: Option<&AuditEntry> = None;
        for e in &self.entries {
            if let Some(p) = prev { if e.prev_hash != p.entry_hash || e.seq != p.seq + 1 { return Err(e.seq); } }
            if entry_hash(e.seq, &e.rec, &e.prev_hash) != e.entry_hash { return Err(e.seq); }
            prev = Some(e);
        }
        match prev { Some(p) if p.entry_hash != self.head => Err(p.seq), _ => Ok(()) }
    }
    /// Text dump (one line per entry).
    pub fn dump(&self) -> String {
        self.entries.iter().map(|e| format!("{} t={} src={} dst={} action={} args={} decision={} result={} receipt={} link={} prev={} hash={}\n",
            e.seq, e.rec.time_ms, e.rec.src, e.rec.dst, e.rec.action, e.rec.args, e.rec.decision, e.rec.result, e.rec.receipt_id, e.rec.link,
            &hex(&e.prev_hash)[..16], &hex(&e.entry_hash)[..16])).collect()
    }
    /// Test hook: mutable access to an entry (to prove tampering is detected).
    pub fn entry_mut_for_test(&mut self, i: usize) -> Option<&mut AuditEntry> { self.entries.get_mut(i) }
}
