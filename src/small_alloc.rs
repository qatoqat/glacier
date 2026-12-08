//! Size-class pages for the main thread's small allocations (<= 512 B), under the system allocator.
//!
//! Why: glibc puts an 8 B header on every block and rounds to 16 B (a 64 B GC object takes 80 B,
//! anything up to 24 B takes 32 B), and small long-lived objects end up scattered between big
//! short-lived ones, leaving 1-4.5 KB holes that hold no whole page and so never go back to the
//! system. Here each size (in 8 B steps) has its own 4 KiB pages, again per placement hint
//! (`ruffle_core::alloc_hint`), slots carry no header (`dealloc` gets the layout, and the address
//! tells the class), pages are filled lowest address first, and a page whose last object is freed
//! goes back to the system soon after (`MADV_DONTNEED`, past a ring of 64 recently emptied pages).
//!
//! Town after login and a GC (devtools build): RSS ~153 -> ~120 MiB. The hint matters most: the
//! login's AS3 JSON decoding makes ~390k token objects of the same 80 B as the records it keeps;
//! sharing pages, one record in ~12 slots kept ~8.3k pages (33 MB) resident.
//!
//! Soundness under concurrency: all bookkeeping (`State`) belongs to the one thread that called
//! [`enable`] (the main thread, which runs the player and the renderer and allocates nearly all
//! small long-lived objects). Other threads allocate from `System` as before. A small block freed
//! by another thread is pushed on a lock-free stack (`REMOTE`) that the main thread takes over at
//! its next small allocation or free. Whether a pointer is ours is decided by its address alone
//! (one reserved mapping), so any thread can route a `dealloc` correctly.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, UnsafeCell};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};

const PAGE: usize = 4096;
/// Largest size served here.
const MAX: usize = 512;
/// Address space per class (reserved without commit; only touched pages are resident).
const SPAN_SHIFT: u32 = 27;
const SPAN: usize = 1 << SPAN_SHIFT;
const PAGES: usize = SPAN / PAGE;
const WORDS: usize = PAGES / 64;
/// One class per multiple of 8 bytes, so objects of different sizes (mostly of different types,
/// with different lifetimes) don't share pages; and that again per placement hint
/// (`ruffle_core::alloc_hint`), for objects of one size whose lifetimes the player can tell apart.
const SIZES: usize = MAX / 8;
const BUCKETS: usize = ruffle_core::alloc_hint::BUCKETS as usize;
const CLASSES: usize = SIZES * BUCKETS;
const LEN: usize = CLASSES * SPAN;
/// Empty pages kept resident (for reuse) before the oldest goes back to the system.
const RING: usize = 64;

/// Block size of class `c`.
#[inline]
const fn class_size(c: usize) -> usize {
    (c % SIZES + 1) * 8
}

#[derive(Clone, Copy)]
struct Meta {
    /// Offset + 1 of the first free slot (its first two bytes hold the next one's); 0 = none.
    free: u16,
    /// Slots handed out.
    used: u16,
    /// Offset of the first never-used slot.
    bump: u16,
    /// Empty and waiting in the ring to be released.
    pending: bool,
}

const META0: Meta = Meta { free: 0, used: 0, bump: 0, pending: false };

struct State {
    /// Per class: first bitmap word that may have a set bit.
    hint: [u32; CLASSES],
    /// Per class: pages ever handed out (the rest of the span is untouched).
    frontier: [u32; CLASSES],
    /// Per class and page (in the `TABLES` mapping): `[[Meta; PAGES]; CLASSES]`, then a bit per
    /// page with a free slot, released pages included: `[[u64; WORDS]; CLASSES]`.
    meta: *mut [Meta; PAGES],
    bits: *mut [u64; WORDS],
    /// Recently emptied pages (class, page), oldest at `ring_head`.
    ring: [(u16, u32); RING],
    ring_head: usize,
    ring_len: usize,
}

struct Owned(UnsafeCell<State>);
// SAFETY: only the thread that won `CLAIMED` in `enable` ever touches the state (see the module doc).
unsafe impl Sync for Owned {}

static STATE: Owned = Owned(UnsafeCell::new(State {
    hint: [0; CLASSES],
    frontier: [0; CLASSES],
    meta: std::ptr::null_mut(),
    bits: std::ptr::null_mut(),
    ring: [(0, 0); RING],
    ring_head: 0,
    ring_len: 0,
}));
static CLAIMED: AtomicBool = AtomicBool::new(false);
/// Start of the reserved mapping; 0 = not enabled.
static BASE: AtomicUsize = AtomicUsize::new(0);
/// Small blocks freed by other threads (linked through their first word).
static REMOTE: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());
/// Bytes handed out (class sizes) and pages resident; written only by the owning thread.
static USED: AtomicUsize = AtomicUsize::new(0);
static RESIDENT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static OWNER: Cell<bool> = const { Cell::new(false) };
}

/// Maps `len` bytes of zeroed, uncommitted memory without huge pages.
#[cfg(target_os = "linux")]
fn reserve(len: usize) -> Option<*mut u8> {
    // SAFETY: a fresh private anonymous mapping; nothing else refers to it.
    let p = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
            -1,
            0,
        )
    };
    if p == libc::MAP_FAILED {
        return None;
    }
    // SAFETY: advice on the mapping made above. Huge pages would defeat page-sized release.
    unsafe { libc::madvise(p, len, libc::MADV_NOHUGEPAGE) };
    Some(p as *mut u8)
}

/// Serves this thread's small allocations from size-class pages from now on. Only the first
/// caller in the process gets them; `GLACIER_SMALL_ALLOC=0` leaves everything to the system.
#[cfg(target_os = "linux")]
pub fn enable() {
    if std::env::var_os("GLACIER_SMALL_ALLOC").is_some_and(|v| v == "0") {
        return;
    }
    if CLAIMED.swap(true, Ordering::AcqRel) {
        return;
    }
    let meta_len = CLASSES * PAGES * size_of::<Meta>();
    let Some(tables) = reserve(meta_len + CLASSES * WORDS * 8) else { return };
    let Some(base) = reserve(LEN) else { return };
    // SAFETY: this thread won `CLAIMED`, so it is the only one ever to touch the state.
    let s = unsafe { state() };
    s.meta = tables as *mut [Meta; PAGES];
    // SAFETY: inside the tables mapping (8-aligned: `Meta` is 8 bytes).
    s.bits = unsafe { tables.add(meta_len) } as *mut [u64; WORDS];
    OWNER.with(|o| o.set(true));
    BASE.store(base as usize, Ordering::Release);
}

/// (bytes handed out, bytes resident) in the size-class pages.
pub fn stats() -> (usize, usize) {
    (USED.load(Ordering::Relaxed), RESIDENT.load(Ordering::Relaxed) * PAGE)
}

/// Per class in use: (bucket, size, live objects, resident pages, resident pages by fill in
/// eighths: empty, <=1/8, ..., full), for the owning thread only.
pub fn classes() -> Option<Vec<(usize, usize, usize, usize, [u32; 9])>> {
    if !is_owner() {
        return None;
    }
    // Allocates up front: nothing below may allocate (that would change the tables being read).
    let mut out = Vec::with_capacity(CLASSES);
    // SAFETY: the owning thread (checked above); the reference ends with this statement.
    let (meta, frontier) = unsafe {
        let s = state();
        (s.meta, s.frontier)
    };
    for c in 0..CLASSES {
        let size = class_size(c);
        let cap = PAGE / size;
        let n = frontier[c] as usize;
        if n == 0 {
            continue;
        }
        // SAFETY: row `c` of the meta table, not written while this loop runs (no allocation).
        let pages = unsafe { &(&*meta.add(c))[..n] };
        let mut fill = [0u32; 9];
        for m in pages.iter().filter(|m| m.bump != 0) {
            fill[(m.used as usize * 8).div_ceil(cap)] += 1;
        }
        let live = pages.iter().map(|m| m.used as usize).sum();
        out.push((c / SIZES, size, live, pages.iter().filter(|m| m.bump != 0).count(), fill));
    }
    Some(out)
}

/// (live blocks, capacity) of the size-class page holding `ptr`, on the owning thread only
/// (diagnostics: memprof's page-fill split).
pub fn page_fill(ptr: usize) -> Option<(u16, u16)> {
    let off = ours(ptr as *mut u8)?;
    if !is_owner() {
        return None;
    }
    let c = off >> SPAN_SHIFT;
    let idx = (off & (SPAN - 1)) / PAGE;
    // SAFETY: the owning thread; a read of one meta entry.
    let used = unsafe { (*state().meta.add(c))[idx].used };
    Some((used, (PAGE / class_size(c)) as u16))
}

#[inline]
fn is_owner() -> bool {
    OWNER.try_with(|o| o.get()).unwrap_or(false)
}

/// Offset of `ptr` in the reserved mapping, if it is ours.
#[inline]
fn ours(ptr: *mut u8) -> Option<usize> {
    let base = BASE.load(Ordering::Relaxed);
    let off = (ptr as usize).wrapping_sub(base);
    (base != 0 && off < LEN).then_some(off)
}

/// Size class (without bucket) for `layout`, if small enough.
#[inline]
fn class_for(layout: Layout) -> Option<usize> {
    let (size, align) = (layout.size(), layout.align());
    if size > MAX || align > 16 {
        return None;
    }
    // A size that is a multiple of 16 in page-aligned pages gives 16-aligned blocks.
    let size = if align > 8 { size.max(1).next_multiple_of(16) } else { size.max(1) };
    Some(size.div_ceil(8) - 1)
}

/// The owning thread's state.
///
/// # Safety
/// Only on the owning thread, and no other reference from this function may be alive.
#[inline]
#[allow(clippy::mut_from_ref)]
unsafe fn state() -> &'static mut State {
    // SAFETY: by the caller's contract.
    unsafe { &mut *STATE.0.get() }
}

/// # Safety
/// Owning thread only.
#[inline]
unsafe fn take_remote(s: &mut State, base: usize) {
    if REMOTE.load(Ordering::Relaxed).is_null() {
        return;
    }
    let mut p = REMOTE.swap(std::ptr::null_mut(), Ordering::Acquire);
    while !p.is_null() {
        // SAFETY: pushed by `push_remote`, which wrote the next link in the block's first word.
        let next = unsafe { *(p as *mut *mut u8) };
        // SAFETY: a block of ours, freed once.
        unsafe { free_local(s, base, p as usize - base) };
        p = next;
    }
}

fn push_remote(p: *mut u8) {
    let mut head = REMOTE.load(Ordering::Relaxed);
    loop {
        // SAFETY: the block is at least 8 B, 8-aligned, and now dead to its owner.
        unsafe { *(p as *mut *mut u8) = head };
        match REMOTE.compare_exchange_weak(head, p, Ordering::Release, Ordering::Relaxed) {
            Ok(_) => return,
            Err(h) => head = h,
        }
    }
}

/// # Safety
/// Owning thread only.
#[inline]
unsafe fn alloc_small(c: usize) -> *mut u8 {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: owning thread (caller); the only reference.
    let s = unsafe { state() };
    // SAFETY: owning thread.
    unsafe { take_remote(s, base) };
    let size = class_size(c);
    // SAFETY: row `c` of the bitmap, owned by this thread; no other reference to it is alive.
    let bits = unsafe { &mut *s.bits.add(c) };
    let end = (s.frontier[c] as usize).div_ceil(64);
    let mut w = s.hint[c] as usize;
    while w < end && bits[w] == 0 {
        w += 1;
    }
    let idx = if w < end {
        s.hint[c] = w as u32;
        w * 64 + bits[w].trailing_zeros() as usize
    } else {
        let idx = s.frontier[c] as usize;
        if idx == PAGES {
            return std::ptr::null_mut();
        }
        s.frontier[c] += 1;
        bits[idx / 64] |= 1 << (idx % 64);
        s.hint[c] = (idx / 64) as u32;
        idx
    };
    let page = base + (c << SPAN_SHIFT) + idx * PAGE;
    // SAFETY: row `c` of the meta table, owned by this thread; no other reference to it is alive.
    let m = unsafe { &mut (*s.meta.add(c))[idx] };
    let off = if m.free != 0 {
        let off = (m.free - 1) as usize;
        // SAFETY: a free slot of this page; its first two bytes hold the next free offset.
        m.free = unsafe { *((page + off) as *const u16) };
        off
    } else {
        let off = m.bump as usize;
        if off == 0 {
            RESIDENT.store(RESIDENT.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
        }
        m.bump += size as u16;
        off
    };
    m.used += 1;
    m.pending = false;
    if m.used as usize == PAGE / size {
        bits[idx / 64] &= !(1 << (idx % 64));
    }
    USED.store(USED.load(Ordering::Relaxed) + size, Ordering::Relaxed);
    (page + off) as *mut u8
}

/// # Safety
/// Owning thread only; `off` is the offset of a live block of ours.
#[inline]
unsafe fn free_local(s: &mut State, base: usize, off: usize) {
    let c = off >> SPAN_SHIFT;
    let idx = (off & (SPAN - 1)) / PAGE;
    let in_page = off % PAGE;
    let size = class_size(c);
    // SAFETY: row `c` of the meta table, owned by this thread; no other reference to it is alive.
    let m = unsafe { &mut (*s.meta.add(c))[idx] };
    // SAFETY: the block is ours and dead; its first two bytes now link the free list.
    unsafe { *((base + off) as *mut u16) = m.free };
    m.free = in_page as u16 + 1;
    if m.used as usize == PAGE / size {
        // SAFETY: row `c` of the bitmap, owned by this thread.
        unsafe { (*s.bits.add(c))[idx / 64] |= 1 << (idx % 64) };
        if ((idx / 64) as u32) < s.hint[c] {
            s.hint[c] = (idx / 64) as u32;
        }
    }
    m.used -= 1;
    USED.store(USED.load(Ordering::Relaxed) - size, Ordering::Relaxed);
    if m.used != 0 {
        return;
    }
    m.pending = true;
    if s.ring_len == RING {
        let (oc, oi) = s.ring[s.ring_head];
        s.ring_head = (s.ring_head + 1) % RING;
        s.ring_len -= 1;
        // SAFETY: a meta entry owned by this thread (`m` is not used past this point).
        let om = unsafe { &mut (*s.meta.add(oc as usize))[oi as usize] };
        if om.pending && om.used == 0 {
            *om = META0;
            let page = base + ((oc as usize) << SPAN_SHIFT) + oi as usize * PAGE;
            // SAFETY: a page of ours with no live block; it reads back as zeros.
            unsafe { libc::madvise(page as *mut libc::c_void, PAGE, libc::MADV_DONTNEED) };
            RESIDENT.store(RESIDENT.load(Ordering::Relaxed) - 1, Ordering::Relaxed);
        }
    }
    s.ring[(s.ring_head + s.ring_len) % RING] = (c as u16, idx as u32);
    s.ring_len += 1;
}

/// # Safety
/// `off` is the offset of a live block of ours, freed by this call.
#[inline]
unsafe fn free_ours(p: *mut u8, off: usize) {
    if is_owner() {
        let base = BASE.load(Ordering::Relaxed);
        // SAFETY: owning thread; the only reference.
        let s = unsafe { state() };
        // SAFETY: owning thread.
        unsafe {
            take_remote(s, base);
            free_local(s, base, off);
        }
    } else {
        push_remote(p);
    }
}

pub struct SmallAlloc;

impl SmallAlloc {
    /// A block from the size-class pages (class and this thread's hint), if this thread owns them.
    #[inline]
    fn small(layout: Layout) -> *mut u8 {
        if let Some(c) = class_for(layout)
            && is_owner()
        {
            let bucket = ruffle_core::alloc_hint::get() as usize;
            // SAFETY: owning thread.
            return unsafe { alloc_small(bucket * SIZES + c) };
        }
        std::ptr::null_mut()
    }
}

// SAFETY: blocks of ours are distinct slots of at least the requested size and alignment (class
// sizes are multiples of 8, and of 16 when 16 is asked for, in page-aligned pages); everything
// else is `System`'s, and the address range tells which is which.
unsafe impl GlobalAlloc for SmallAlloc {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = Self::small(layout);
        if !p.is_null() {
            return p;
        }
        // SAFETY: forwarded.
        unsafe { System.alloc(layout) }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = Self::small(layout);
        if !p.is_null() {
            // SAFETY: a fresh block of at least `layout.size()` bytes.
            unsafe { p.write_bytes(0, layout.size()) };
            return p;
        }
        // SAFETY: forwarded.
        unsafe { System.alloc_zeroed(layout) }
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        match ours(ptr) {
            // SAFETY: a live block of ours, freed once by the caller's contract.
            Some(off) => unsafe { free_ours(ptr, off) },
            // SAFETY: forwarded.
            None => unsafe { System.dealloc(ptr, layout) },
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let Ok(new_layout) = Layout::from_size_align(new_size, layout.align()) else {
            return std::ptr::null_mut();
        };
        let off = ours(ptr);
        if off.is_none() && (class_for(new_layout).is_none() || !is_owner()) {
            // SAFETY: forwarded.
            return unsafe { System.realloc(ptr, layout, new_size) };
        }
        // Same size class (any bucket): stays.
        if let Some(off) = off
            && class_for(new_layout) == Some((off >> SPAN_SHIFT) % SIZES)
        {
            return ptr;
        }
        // Moving between classes, or between here and the system.
        // SAFETY: a valid non-zero layout.
        let p = unsafe { self.alloc(new_layout) };
        if !p.is_null() {
            // SAFETY: both blocks are live and distinct, each at least this long.
            unsafe { std::ptr::copy_nonoverlapping(ptr, p, layout.size().min(new_size)) };
            // SAFETY: the old block, freed once.
            unsafe { self.dealloc(ptr, layout) };
        }
        p
    }
}
