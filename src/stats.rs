//! F3 stats: frames drawn per second, process CPU and resident memory, measured about once a
//! second, and more with `detail`; the app shows them in glacier's in-game UI or, without one, over the frame.

use crate::detail::Detail;
use ruffle_render_wgpu::damage;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub struct Stats {
    pub enabled: bool,
    /// With the second level (see `detail`): what draws.
    pub more: Option<String>,
    /// The latest lines, for the control socket's `stats`.
    pub last: String,
    frames: u32,
    since: Instant,
    /// The whole process's and the main thread's (Ruffle's) CPU time so far.
    cpu_ticks: Option<(u64, u64)>,
    /// The last frame, and the longest time between two since the last lines.
    last_frame: Instant,
    longest: Duration,
    redraws: [u64; 5],
    /// How long the graphics card has worked for this process so far (ns).
    gpu: Option<u64>,
}

impl Stats {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            enabled: false,
            more: None,
            last: String::new(),
            frames: 0,
            since: now,
            cpu_ticks: cpu_ticks(),
            last_frame: now,
            longest: Duration::ZERO,
            redraws: damage::stats(),
            gpu: None,
        }
    }

    pub fn frame(&mut self) {
        self.frames += 1;
        let before = std::mem::replace(&mut self.last_frame, Instant::now());
        self.longest = self.longest.max(self.last_frame - before);
    }

    /// Fresh lines about once a second while enabled. `drawn` is the size of what the movie is drawn
    /// into, and how much larger than the window that is.
    pub fn update(&mut self, drawn: impl FnOnce() -> ((u32, u32), f64)) -> Option<String> {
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
        // What closing the app would free: much of its resident memory is Android's own libraries,
        // there for all apps.
        #[cfg(target_os = "android")]
        let memory = crate::android::memory(self.more.is_some()).or(memory);
        self.frames = 0;
        self.since = Instant::now();
        self.cpu_ticks = ticks;
        let parts: Vec<String> = [Some(format!("{fps:.0} fps")), cpu, memory].into_iter().flatten().collect();
        self.last = parts.join("\n");
        let (redraws, longest) = (damage::stats(), std::mem::take(&mut self.longest));
        let before = std::mem::replace(&mut self.redraws, redraws);
        // Only looked for when shown: it reads a file for each open one.
        let gpu = self.more.as_ref().and_then(|_| gpu_time());
        let gpu_before = std::mem::replace(&mut self.gpu, gpu);
        if let Some(renderer) = &self.more {
            let seconds = elapsed.as_secs_f64();
            let (size, scale) = drawn();
            let gpu = gpu.zip(gpu_before).map(|(now, before)| now.saturating_sub(before) as f64 / 1e7 / seconds);
            let detail = Detail { seconds, redraws, before, gpu, longest: longest.as_secs_f64() * 1000.0, size, scale, renderer };
            self.last += "\n";
            self.last += &detail.lines();
            self.last += "\n";
            self.last += &crate::traffic::line();
        }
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

/// The graphics card's time for this process (ns), from the drivers that tell (amdgpu, i915, xe).
fn gpu_time() -> Option<u64> {
    let mut clients = BTreeMap::new();
    for file in std::fs::read_dir("/proc/self/fdinfo").ok()?.flatten() {
        let Ok(info) = std::fs::read_to_string(file.path()) else { continue };
        let value = |name: &str| info.lines().find_map(|line| line.strip_prefix(name)?.split_whitespace().next()?.parse::<u64>().ok());
        let time = value("drm-engine-gfx:").or(value("drm-engine-render:"));
        // Several files of one client tell the same.
        if let (Some(client), Some(time)) = (value("drm-client-id:"), time) {
            clients.insert(client, time);
        }
    }
    (!clients.is_empty()).then(|| clients.values().sum())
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
