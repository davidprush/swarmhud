//! Helpers shared by the simulation binaries: per-run key files and child process reaping.

use crate::keys_hex;
use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use swarmhud_signing::keys::pair_index;
use swarmhud_signing::sha::unhex;
use swarmhud_signing::SwarmKeys;

/// Result type of the simulation binaries.
pub type Res<T> = Result<T, Box<dyn Error>>;

/// Write keys as hex text to a new 0600 file.
pub fn write_keys(path: &Path, k: &SwarmKeys) -> Res<()> {
    let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    f.write_all(keys_hex(k).as_bytes())?;
    Ok(())
}

/// Read a key file written by [write_keys].
pub fn read_keys(path: &Path) -> Res<SwarmKeys> {
    let mut k = SwarmKeys { run: [0; 16], beacon: [0; 32], pairs: [[0; 32]; 3] };
    for line in fs::read_to_string(path)?.lines() {
        let (name, v) = line.split_once(' ').ok_or("bad key file")?;
        let n = if name == "run" { 16 } else { 32 };
        let b = unhex(v, n).ok_or("bad key hex")?;
        match name {
            "run" => k.run.copy_from_slice(&b),
            "beacon" => k.beacon.copy_from_slice(&b),
            _ => {
                let mut it = name.trim_start_matches("pair-").split('-').filter_map(|x| x.parse::<u8>().ok());
                let (x, y) = (it.next().ok_or("bad pair")?, it.next().ok_or("bad pair")?);
                k.pairs[pair_index(x, y).ok_or("bad pair")?].copy_from_slice(&b);
            }
        }
    }
    Ok(k)
}

/// Children killed and reaped on every exit path.
#[derive(Default)]
pub struct Kids(pub Vec<(String, Child)>);

impl Kids {
    /// Spawn the current executable with args; stdout/stderr to dir/name.out and .err.
    pub fn spawn(&mut self, dir: &Path, name: &str, args: &[String]) -> Res<()> {
        let exe = std::env::current_exe()?;
        let out = File::create(dir.join(format!("{name}.out")))?;
        let err = File::create(dir.join(format!("{name}.err")))?;
        let c = Command::new(exe).args(args).stdin(Stdio::null()).stdout(out).stderr(err).spawn()?;
        self.0.push((name.to_string(), c));
        Ok(())
    }

    /// Wait for all children until deadline; returns (name, exit code). Kills everything on timeout.
    pub fn wait_all(&mut self, deadline: std::time::Instant) -> Res<Vec<(String, Option<i32>)>> {
        let mut codes: Vec<(String, Option<i32>)> = Vec::new();
        loop {
            let mut all = true;
            for (name, c) in self.0.iter_mut() {
                if let Some(st) = c.try_wait()? {
                    if !codes.iter().any(|(n, _)| n == name) { codes.push((name.clone(), st.code())); }
                } else { all = false; }
            }
            if all { return Ok(codes); }
            if std::time::Instant::now() > deadline { self.kill_all(); return Err("timeout: children killed".into()); }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    fn kill_all(&mut self) {
        for (_, c) in self.0.iter_mut() {
            if let Ok(None) = c.try_wait() { let _ = c.kill(); }
            let _ = c.wait();
        }
    }
}

impl Drop for Kids {
    fn drop(&mut self) { self.kill_all(); }
}
