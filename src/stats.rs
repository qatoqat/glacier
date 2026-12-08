//! F3 stats: frames drawn per second, process CPU and resident memory, measured about once a
//! second; the app shows them in glacier's in-game UI or, without one, over the frame.

use std::time::{Duration, Instant};

pub struct Stats {
    pub enabled: bool,
    /// The latest lines, for the control socket's `stats`.
    pub last: String,
    frames: u32,
    since: Instant,
    /// The whole process's and the main thread's (Ruffle's) CPU time so far.
    cpu_ticks: Option<(u64, u64)>,
}

impl Stats {
    pub fn new() -> Self {
        Self { enabled: false, last: String::new(), frames: 0, since: Instant::now(), cpu_ticks: cpu_ticks() }
    }

    pub fn frame(&mut self) {
        self.frames += 1;
    }

    /// Fresh lines about once a second while enabled.
    pub fn update(&mut self) -> Option<String> {
        let elapsed = self.since.elapsed();
        if !self.enabled || elapsed < Duration::from_secs(1) {
            return None;
        }
        let fps = f64::from(self.frames) / elapsed.as_secs_f64();
        let ticks = cpu_ticks();
        // Like `top`, as a share of one core: Ruffle does nearly all its work on one thread,
        // the main one, whose share is what limits smoothness.
        let cpu = match (self.cpu_ticks, ticks) {
            (Some(before), Some(now)) => {
                let percent = |a: u64, b: u64| 100.0 * (b - a) as f64 / USER_HZ / elapsed.as_secs_f64();
                Some(format!("CPU {:.0}% 1 core, main {:.0}%", percent(before.0, now.0), percent(before.1, now.1)))
            }
            _ => None,
        };
        let memory = resident_mib().map(|mib| format!("{mib:.0} MiB"));
        self.frames = 0;
        self.since = Instant::now();
        self.cpu_ticks = ticks;
        let parts: Vec<String> = [Some(format!("{fps:.0} fps")), cpu, memory].into_iter().flatten().collect();
        self.last = parts.join("\n");
        Some(self.last.clone())
    }

    /// Returns whether this changed anything.
    pub fn set_enabled(&mut self, enabled: bool) -> bool {
        if self.enabled == enabled {
            return false;
        }
        self.enabled = enabled;
        self.frames = 0;
        self.since = Instant::now();
        self.cpu_ticks = cpu_ticks();
        true
    }
}

/// User + system CPU time of the whole process and of the main thread (the caller), in clock
/// ticks.
fn cpu_ticks() -> Option<(u64, u64)> {
    Some((ticks("/proc/self/stat")?, ticks("/proc/thread-self/stat")?))
}

fn ticks(stat: &str) -> Option<u64> {
    let stat = std::fs::read_to_string(stat).ok()?;
    // Fields after the parenthesised command name; utime and stime are the 12th and 13th.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    Some(fields.next()?.parse::<u64>().ok()? + fields.next()?.parse::<u64>().ok()?)
}

/// Linux reports CPU time in USER_HZ ticks, which is 100 on every mainstream platform.
const USER_HZ: f64 = 100.0;

fn resident_mib() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let kib: f64 = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?.trim().split(' ').next()?.parse().ok()?;
    Some(kib / 1024.0)
}
