//! A small sampling heap profiler (feature `memprof`), for finding what holds the live heap
//! without an external tool.
//!
//! Every allocation adds its size to a per-thread byte counter; when the counter passes a random
//! threshold (exponential, mean [`MEAN`] bytes) the allocation is sampled: its call stack is taken
//! with libgcc's `_Unwind_Backtrace` (linked by std already, allocation-free) and kept in fixed
//! static tables until it's freed. A sampled allocation of `size` bytes stands for
//! `size / (1 - e^(-size / MEAN))` bytes, so the weights add up to an unbiased estimate of the
//! live heap by call stack.
//!
//! `dump` writes `weight_bytes count ip ip ...` lines (live samples grouped by stack) followed by
//! `/proc/self/maps`, for `glacier-testkit/memprof-report.py` to symbolize with `addr2line`.

use std::alloc::{GlobalAlloc, Layout};
#[cfg(target_os = "linux")]
use crate::small_alloc::SmallAlloc as Inner;
#[cfg(not(target_os = "linux"))]
use std::alloc::System as Inner;
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Mean bytes between samples.
const MEAN: f64 = 64.0 * 1024.0;
/// Frames kept per stack (after skipping the profiler's own).
const DEPTH: usize = 28;
/// Live samples held at once (open addressing, power of two).
const SAMPLES: usize = 1 << 17;
/// Distinct stacks held (open addressing, power of two).
const STACKS: usize = 1 << 15;

pub struct Profiler;

#[derive(Clone, Copy)]
struct Sample {
    /// Allocation address; 0 = empty slot, 1 = deleted.
    ptr: usize,
    weight: u64,
    stack: u32,
}

#[derive(Clone, Copy)]
struct Stack {
    hash: u64,
    len: u32,
    ips: [usize; DEPTH],
    /// Weight of every sample ever taken here, freed or not (allocation churn).
    churn: u64,
}

struct Tables {
    samples: [Sample; SAMPLES],
    stacks: [Stack; STACKS],
    live: usize,
    stacks_used: usize,
    dropped: u64,
}

static TABLES: Mutex<Tables> = Mutex::new(Tables {
    samples: [Sample { ptr: 0, weight: 0, stack: 0 }; SAMPLES],
    stacks: [Stack { hash: 0, len: 0, ips: [0; DEPTH], churn: 0 }; STACKS],
    live: 0,
    stacks_used: 0,
    dropped: 0,
});
static SEED: AtomicU64 = AtomicU64::new(0x9e37_79b9_7f4a_7c15);

/// Focus mode (`GLACIER_MEMPROF_SIZE=LO-HI`, `GLACIER_MEMPROF_EVERY=N`): only allocations of
/// LO..=HI bytes are sampled, every N-th exactly (weight size x N), with `GLACIER_MEMPROF_DEPTH`
/// frames. Packed lo | hi << 16 | n << 32 | depth << 48;
/// u64::MAX = not read yet, 0 = off.
static FOCUS: AtomicU64 = AtomicU64::new(u64::MAX);

fn focus() -> u64 {
    let f = FOCUS.load(Ordering::Relaxed);
    if f != u64::MAX {
        return f;
    }
    // getenv does not allocate.
    let num = |name: &std::ffi::CStr| -> Option<&'static str> {
        // SAFETY: getenv returns null or a NUL-terminated string that stays valid (env not modified).
        let p = unsafe { libc::getenv(name.as_ptr()) };
        (!p.is_null()).then(|| unsafe { std::ffi::CStr::from_ptr(p) }.to_str().ok()).flatten()
    };
    let f = num(c"GLACIER_MEMPROF_SIZE")
        .and_then(|v| v.split_once('-'))
        .and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?)))
        .map(|(lo, hi)| {
            let n = num(c"GLACIER_MEMPROF_EVERY").and_then(|v| v.parse::<u64>().ok()).unwrap_or(1).max(1);
            let d = num(c"GLACIER_MEMPROF_DEPTH").and_then(|v| v.parse::<u64>().ok()).unwrap_or(DEPTH as u64);
            lo | hi << 16 | (n & 0xffff) << 32 | d << 48
        })
        .unwrap_or(0);
    FOCUS.store(f, Ordering::Relaxed);
    f
}

thread_local! {
    /// Allocations of the focus sizes seen on this thread.
    static FOCUS_SEEN: Cell<u64> = const { Cell::new(0) };
    /// Bytes left before the next sample on this thread.
    static UNTIL: Cell<i64> = const { Cell::new(-1) };
    /// Set while this thread is inside the profiler (no sampling of its own allocations).
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

fn next_threshold() -> i64 {
    // xorshift on a shared seed; quality hardly matters, independence across samples does.
    let mut x = SEED.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed);
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    let u = ((x >> 11) as f64 + 0.5) / (1u64 << 53) as f64;
    (-u.ln() * MEAN) as i64 + 1
}

fn slot(ptr: usize) -> usize {
    (ptr.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40) & (SAMPLES - 1)
}

#[repr(C)]
struct UnwindContext {
    _private: [u8; 0],
}
unsafe extern "C" {
    fn _Unwind_Backtrace(
        trace: extern "C" fn(*mut UnwindContext, *mut c_void) -> i32,
        arg: *mut c_void,
    ) -> i32;
    fn _Unwind_GetIP(ctx: *mut UnwindContext) -> usize;
}

struct Walk {
    ips: [usize; DEPTH],
    len: usize,
    skip: usize,
    /// Frames kept (`GLACIER_MEMPROF_DEPTH` in focus mode, for fewer distinct stacks).
    max: usize,
}

extern "C" fn step(ctx: *mut UnwindContext, arg: *mut c_void) -> i32 {
    // SAFETY: `arg` is the `Walk` passed to `_Unwind_Backtrace` below, alive for the call.
    let walk = unsafe { &mut *(arg as *mut Walk) };
    if walk.skip > 0 {
        walk.skip -= 1;
        return 0;
    }
    // SAFETY: `ctx` is the context the unwinder handed to this callback.
    let ip = unsafe { _Unwind_GetIP(ctx) };
    if ip == 0 || walk.len == walk.max {
        return 5; // _URC_END_OF_STACK
    }
    walk.ips[walk.len] = ip;
    walk.len += 1;
    0
}

fn record(ptr: usize, size: usize) {
    let max = if focus() != 0 { ((focus() >> 48) as usize).clamp(1, DEPTH) } else { DEPTH };
    let mut walk = Walk { ips: [0; DEPTH], len: 0, skip: 1, max };
    // SAFETY: `step` only writes into `walk`, which outlives the call.
    unsafe { _Unwind_Backtrace(step, &mut walk as *mut Walk as *mut c_void) };
    let f = focus();
    let weight = if f != 0 {
        size as u64 * ((f >> 32) & 0xffff)
    } else {
        let s = size as f64;
        (s / (1.0 - (-s / MEAN).exp())) as u64
    };
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &ip in &walk.ips[..walk.len] {
        hash = (hash ^ ip as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    let Ok(mut guard) = TABLES.lock() else { return };
    let t = &mut *guard;
    // The stack: find or add.
    let mut i = (hash >> 17) as usize & (STACKS - 1);
    let stack = loop {
        let s = &mut t.stacks[i];
        if s.len == 0 {
            if t.stacks_used * 4 >= STACKS * 3 {
                t.dropped += 1;
                return;
            }
            *s = Stack { hash, len: walk.len as u32, ips: walk.ips, churn: 0 };
            t.stacks_used += 1;
            break i;
        }
        if s.hash == hash && s.len as usize == walk.len && s.ips[..walk.len] == walk.ips[..walk.len] {
            break i;
        }
        i = (i + 1) & (STACKS - 1);
    };
    t.stacks[stack].churn += weight;
    if t.live * 4 >= SAMPLES * 3 {
        t.dropped += 1;
        return;
    }
    let mut i = slot(ptr);
    while t.samples[i].ptr > 1 {
        i = (i + 1) & (SAMPLES - 1);
    }
    t.samples[i] = Sample { ptr, weight, stack: stack as u32 };
    t.live += 1;
}

fn forget(ptr: usize) {
    let Ok(mut t) = TABLES.lock() else { return };
    if t.live == 0 {
        return;
    }
    let mut i = slot(ptr);
    loop {
        match t.samples[i].ptr {
            0 => return,
            p if p == ptr => {
                t.samples[i].ptr = 1;
                t.live -= 1;
                return;
            }
            _ => i = (i + 1) & (SAMPLES - 1),
        }
    }
}

/// Whether this allocation is sampled (and the counter moved on).
fn sampled(size: usize) -> bool {
    let f = focus();
    if f != 0 {
        if (size as u64) < (f & 0xffff) || (size as u64) > ((f >> 16) & 0xffff) {
            return false;
        }
        let Ok(n) = FOCUS_SEEN.try_with(|c| {
            let n = c.get();
            c.set(n + 1);
            n
        }) else {
            return false;
        };
        return n % ((f >> 32) & 0xffff) == 0;
    }
    let Ok(mut until) = UNTIL.try_with(|u| u.get()) else { return false };
    if until < 0 {
        until = next_threshold();
    }
    until -= size as i64;
    let hit = until <= 0;
    if hit {
        until = next_threshold();
    }
    let _ = UNTIL.try_with(|u| u.set(until));
    hit
}

fn guarded(f: impl FnOnce()) {
    if BUSY.try_with(|b| b.replace(true)) == Ok(false) {
        f();
        let _ = BUSY.try_with(|b| b.set(false));
    }
}

// SAFETY: every call is forwarded to `Inner`; the bookkeeping never touches the memory itself.
unsafe impl GlobalAlloc for Profiler {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: forwarded unchanged.
        let p = unsafe { Inner.alloc(layout) };
        if !p.is_null() && sampled(layout.size()) {
            guarded(|| record(p as usize, layout.size()));
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: forwarded unchanged.
        let p = unsafe { Inner.alloc_zeroed(layout) };
        if !p.is_null() && sampled(layout.size()) {
            guarded(|| record(p as usize, layout.size()));
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        guarded(|| forget(ptr as usize));
        // SAFETY: forwarded unchanged.
        unsafe { Inner.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: forwarded unchanged.
        let p = unsafe { Inner.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            guarded(|| forget(ptr as usize));
            if sampled(new_size) {
                guarded(|| record(p as usize, new_size));
            }
        }
        p
    }
}

/// Writes the live samples by stack, then this process's memory map, to `path`.
pub fn dump(path: &str) -> std::io::Result<String> {
    use std::collections::HashMap;
    use std::io::Write;
    // Copy out under the lock (the copy allocates: keep this thread out of the profiler).
    let mut by_stack: HashMap<u32, (u64, u64)> = HashMap::new();
    // Live samples in size-class pages at most 2/8 full (what keeps sparse pages resident).
    let mut sparse: HashMap<u32, (u64, u64)> = HashMap::new();
    let mut churn: HashMap<u32, (u64, u64)> = HashMap::new();
    let mut stacks: Vec<(u32, Vec<usize>)> = Vec::new();
    let (total, dropped) = {
        let _ = BUSY.try_with(|b| b.set(true));
        let t = TABLES.lock().expect("memprof tables");
        let mut total = 0u64;
        for s in t.samples.iter().filter(|s| s.ptr > 1) {
            let e = by_stack.entry(s.stack).or_default();
            e.0 += s.weight;
            e.1 += 1;
            total += s.weight;
            #[cfg(target_os = "linux")]
            if let Some((used, cap)) = crate::small_alloc::page_fill(s.ptr)
                && used as u32 * 4 <= cap as u32
            {
                let e = sparse.entry(s.stack).or_default();
                e.0 += s.weight;
                e.1 += 1;
            }
        }
        for (i, s) in t.stacks.iter().enumerate().filter(|(_, s)| s.churn > 0) {
            churn.insert(i as u32, (s.churn, 1));
        }
        let mut seen = std::collections::HashSet::new();
        for &id in by_stack.keys().chain(churn.keys()) {
            if !seen.insert(id) {
                continue;
            }
            let s = &t.stacks[id as usize];
            stacks.push((id, s.ips[..s.len as usize].to_vec()));
        }
        let dropped = t.dropped;
        drop(t);
        let _ = BUSY.try_with(|b| b.set(false));
        (total, dropped)
    };
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
    writeln!(out, "# memprof mean={MEAN} total={total} dropped={dropped}")?;
    let maps = std::fs::read("/proc/self/maps")?;
    let write_dump = |out: &mut dyn Write, map: &HashMap<u32, (u64, u64)>| -> std::io::Result<()> {
        let mut list: Vec<_> = stacks.iter().filter(|(id, _)| map.contains_key(id)).collect();
        list.sort_by_key(|(id, _)| std::cmp::Reverse(map[id].0));
        for (id, ips) in list {
            let (weight, count) = map[id];
            write!(out, "{weight} {count}")?;
            for ip in ips {
                write!(out, " {ip:x}")?;
            }
            writeln!(out)?;
        }
        writeln!(out, "# maps")?;
        out.write_all(&maps)
    };
    write_dump(&mut out, &by_stack)?;
    if focus() != 0 {
        let mut o = std::io::BufWriter::new(std::fs::File::create(format!("{path}.sparse"))?);
        let t: u64 = sparse.values().map(|v| v.0).sum();
        writeln!(o, "# memprof mean={MEAN} total={t} dropped=0")?;
        write_dump(&mut o, &sparse)?;
        let mut o = std::io::BufWriter::new(std::fs::File::create(format!("{path}.churn"))?);
        let t: u64 = churn.values().map(|v| v.0).sum();
        writeln!(o, "# memprof mean={MEAN} total={t} dropped=0")?;
        write_dump(&mut o, &churn)?;
    }
    Ok(format!("{} stacks, ~{} KiB live, {} KiB in sparse pages, {dropped} dropped", by_stack.len(), total >> 10,
        sparse.values().map(|v| v.0).sum::<u64>() >> 10))
}

/// Walks glibc's main arena (the `[heap]` mapping) chunk by chunk and writes where its free bytes
/// are: free and in-use chunk sizes, pages holding no or few live bytes, the in-use neighbours of
/// small holes, and, in `dump` format (`PATH.stacks`, for memprof-report.py), the sampled
/// allocations next to holes weighted by an estimate of the hole bytes they border.
///
/// Diagnostic only: other threads may allocate from the main arena meanwhile, so the walk reads
/// with volatile loads, checks every header, and stops at the first one that doesn't add up.
#[cfg(target_os = "linux")]
pub fn heapwalk(path: &str) -> std::io::Result<String> {
    use std::collections::HashMap;
    use std::io::Write;
    let maps = std::fs::read_to_string("/proc/self/maps")?;
    let (start, end) = maps
        .lines()
        .find(|l| l.ends_with("[heap]"))
        .and_then(|l| {
            let (a, b) = l.split_whitespace().next()?.split_once('-')?;
            Some((usize::from_str_radix(a, 16).ok()?, usize::from_str_radix(b, 16).ok()?))
        })
        .ok_or_else(|| std::io::Error::other("no [heap] mapping"))?;
    let _ = BUSY.try_with(|b| b.set(true));
    const PAGE: usize = 4096;
    let pages = (end - start) / PAGE;
    // Everything the walk fills is allocated up front (big blocks are mmapped, outside [heap]).
    let mut live_per_page: Vec<u32> = vec![0; pages];
    let mut used_hist: Vec<(u64, u64)> = vec![(0, 0); 64];
    let mut free_hist: Vec<(u64, u64)> = vec![(0, 0); 64];
    // (chunk address, chunk size, hole bytes it borders) for in-use chunks next to holes.
    let mut borders: Vec<(usize, usize, usize)> = Vec::with_capacity(1 << 17);
    let mut pair_hist: Vec<(u64, u64)> = vec![(0, 0); 128 * 128];
    // A few holes of the commonest shape (1-4.5K), with their neighbours: (prev chunk, hole, next).
    let mut examples: Vec<(usize, usize, usize)> = Vec::with_capacity(4096);
    // Neighbour size class: 16 B steps to 1 KiB (2..=64), then 64 + log2 class.
    fn class(size: usize) -> usize {
        if size <= 1024 { size / 16 } else { (64 + (usize::BITS - size.leading_zeros()) as usize).min(127) }
    }
    fn log_class(size: usize) -> usize {
        (usize::BITS - size.leading_zeros()) as usize
    }
    let read = |a: usize| -> usize {
        // SAFETY: `a` is inside the [heap] mapping (checked by the caller), which stays mapped.
        unsafe { std::ptr::read_volatile(a as *const usize) }
    };
    let mut p = start;
    let mut prev: Option<(usize, usize, bool)> = None; // previous chunk (addr, size, in use)
    let mut pending_hole = 0usize; // hole right before the current chunk
    let (mut chunks, mut holes, mut stopped) = (0u64, 0u64, None);
    let (mut used_bytes, mut free_bytes) = (0usize, 0usize);
    while p + 16 <= end {
        let size = read(p + 8) & !7;
        if size < 32 || size % 16 != 0 || p + size > end {
            stopped = Some(p);
            break;
        }
        let next = p + size;
        let in_use = if next + 16 <= end { read(next + 8) & 1 == 1 } else { false }; // top: free
        chunks += 1;
        let lc = log_class(size);
        if in_use {
            used_bytes += size;
            used_hist[lc].0 += 1;
            used_hist[lc].1 += size as u64;
            // Live bytes per page.
            let (mut a, b) = (p, next);
            while a < b {
                let page_end = (a / PAGE + 1) * PAGE;
                let n = page_end.min(b) - a;
                live_per_page[(a - start) / PAGE] += n as u32;
                a += n;
            }
            if pending_hole > 0 && borders.len() < borders.capacity() {
                borders.push((p, size, pending_hole));
            }
            pending_hole = 0;
        } else {
            free_bytes += size;
            free_hist[lc].0 += 1;
            free_hist[lc].1 += size as u64;
            holes += 1;
            if let Some((pa, ps, true)) = prev {
                if borders.len() < borders.capacity() {
                    borders.push((pa, ps, size));
                }
                if (1024..4608).contains(&size) && next + 16 <= end {
                    let nsize = read(next + 8) & !7;
                    let k = class(ps) * 128 + class(nsize);
                    if examples.len() < examples.capacity() {
                        examples.push((pa, p, next));
                    }
                    pair_hist[k].0 += 1;
                    pair_hist[k].1 += size as u64;
                }
            }
            pending_hole = size;
        }
        prev = Some((p, size, in_use));
        p = next;
    }
    // Pages by live bytes.
    let mut density = [0u64; 9]; // 0, <512, <1K, <1.5K, ... by 512, 4K = full
    for &n in &live_per_page {
        density[(n as usize).div_ceil(512).min(8)] += 1;
    }
    // Hole neighbours that were sampled: estimated hole bytes by stack.
    let mut by_stack: HashMap<u32, (u64, u64)> = HashMap::new();
    let mut stacks: Vec<(u32, Vec<usize>)> = Vec::new();
    {
        let t = TABLES.lock().expect("memprof tables");
        for &(chunk, csize, hole) in &borders {
            let mem = chunk + 16;
            let mut i = slot(mem);
            let found = loop {
                match t.samples[i].ptr {
                    0 => break None,
                    q if q == mem => break Some(t.samples[i]),
                    _ => i = (i + 1) & (SAMPLES - 1),
                }
            };
            if let Some(s) = found {
                let alloc = (csize - 8) as f64;
                let e = by_stack.entry(s.stack).or_default();
                e.0 += (hole as f64 * s.weight as f64 / alloc) as u64;
                e.1 += 1;
            }
        }
        for &id in by_stack.keys() {
            let s = &t.stacks[id as usize];
            stacks.push((id, s.ips[..s.len as usize].to_vec()));
        }
    }
    let _ = BUSY.try_with(|b| b.set(false));
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
    writeln!(out, "heap {start:x}-{end:x} {} KiB, {chunks} chunks, {holes} free chunks, used {} KiB, free {} KiB, stopped {stopped:x?}",
        (end - start) >> 10, used_bytes >> 10, free_bytes >> 10)?;
    writeln!(out, "pages by live bytes (0, <=512, <=1K, ... <=4K): {density:?} of {pages}")?;
    writeln!(out, "size class (log2 upper bound): used count/KiB | free count/KiB")?;
    for c in 0..64 {
        if used_hist[c].0 + free_hist[c].0 > 0 {
            writeln!(out, "  <{:>10}: {:>8} {:>8} | {:>7} {:>8}", 1u64 << c, used_hist[c].0, used_hist[c].1 >> 10, free_hist[c].0, free_hist[c].1 >> 10)?;
        }
    }
    writeln!(out, "holes 1-4.5K by neighbour chunk sizes (prev, next): count KiB")?;
    let mut pairs: Vec<(usize, (u64, u64))> = pair_hist.iter().copied().enumerate().filter(|(_, v)| v.0 > 0).collect();
    pairs.sort_by_key(|(_, v)| std::cmp::Reverse(v.1));
    let label = |c: usize| if c <= 64 { format!("{}", c * 16) } else { format!("<2^{}", c - 64) };
    for (k, (n, b)) in pairs.iter().take(40) {
        writeln!(out, "  {:>8} {:>8} | {n:>6} {:>7}", label(k / 128), label(k % 128), b >> 10)?;
    }
    // Contents of up to 6 examples per top neighbour pair (free memory keeps what was there,
    // after glibc's own list pointers in the first 32 bytes).
    let show = |a: usize, n: usize| -> String {
        (0..n).map(|i| {
            // SAFETY: inside the [heap] mapping (a chunk the walk visited), which stays mapped.
            let b = unsafe { std::ptr::read_volatile((a + i) as *const u8) };
            if (0x20..0x7f).contains(&b) { b as char } else { '.' }
        }).collect()
    };
    for (k, _) in pairs.iter().take(4) {
        writeln!(out, "examples {} [hole] {}:", label(k / 128), label(k % 128))?;
        let mut shown = 0;
        for &(pa, h, n) in &examples {
            let (ps, hs, ns) = (read(pa + 8) & !7, read(h + 8) & !7, read(n + 8) & !7);
            if class(ps) * 128 + class(ns) != *k || pa + ps != h || h + hs != n {
                continue;
            }
            writeln!(out, "  prev {pa:x} ({ps}): {:x?}", (0..ps / 8).map(|i| read(pa + 8 * i)).collect::<Vec<_>>())?;
            writeln!(out, "  hole {h:x} ({hs}): {}", show(h + 48, (hs - 48).min(600)))?;
            writeln!(out, "  hole words: {:x?}", (6..(hs / 8).min(30)).map(|i| read(h + 8 * i)).collect::<Vec<_>>())?;
            writeln!(out, "  next {n:x} ({ns}): {:x?} | {}", (0..ns.min(128) / 8).map(|i| read(n + 8 * i)).collect::<Vec<_>>(), show(n + 16, (ns - 16).min(300)))?;
            shown += 1;
            if shown == 6 {
                break;
            }
        }
    }
    drop(out);
    let mut out = std::io::BufWriter::new(std::fs::File::create(format!("{path}.stacks"))?);
    let total: u64 = by_stack.values().map(|v| v.0).sum();
    writeln!(out, "# memprof mean={MEAN} total={total} dropped=0")?;
    stacks.sort_by_key(|(id, _)| std::cmp::Reverse(by_stack[id].0));
    for (id, ips) in &stacks {
        let (weight, count) = by_stack[id];
        write!(out, "{weight} {count}")?;
        for ip in ips {
            write!(out, " {ip:x}")?;
        }
        writeln!(out)?;
    }
    writeln!(out, "# maps")?;
    out.write_all(maps.as_bytes())?;
    Ok(format!("{chunks} chunks, free {} KiB in {holes}, {} sampled hole neighbours, stopped {stopped:x?}", free_bytes >> 10, by_stack.values().map(|v| v.1).sum::<u64>()))
}
