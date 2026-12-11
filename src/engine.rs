//! What glacier takes from its engine, seaweed, under the names the rest of glacier uses.

/// A value ExternalInterface carries (seaweed's `ExtValue`: Undefined, Null, Bool, Number,
/// String, List, Object, as Ruffle's was).
pub use seaweed_embed::ExtValue as Value;

/// A body shared without copying: a movie uses a memory-mapped cached SWF in place.
pub use seaweed_embed::Bytes as SwfBytes;

/// A memory-mapped file's bytes.
struct Mapped(std::sync::Arc<memmap2::Mmap>);

// SAFETY: a mapping stays where it is while the map lives, and cache files are never written in
// place (media_cache.rs, `map`).
unsafe impl seaweed_embed::BytesOwner for Mapped {
    fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// Takes the pages out of this process's memory (they stay in the system's cache).
    fn idle(&self) {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if inexact::on(inexact::RELEASE_MAPPED) {
            // SAFETY: advice on this mapping's own range, read-only and never written: every
            // page reads back from the file unchanged.
            unsafe {
                libc::madvise(self.0.as_ptr() as *mut libc::c_void, self.0.len(), libc::MADV_DONTNEED);
            }
        }
    }
}

pub fn mapped(map: std::sync::Arc<memmap2::Mmap>) -> SwfBytes {
    SwfBytes::from_owner(Mapped(map))
}

/// glacier's optional optimizations that may differ from Flash Player, behind Settings > Misc >
/// Engine. On seaweed the engine's own ones are always on (exact mode is for testing); what is
/// left here is glacier's memory trimming.
pub mod inexact {
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Cached SWFs are memory-mapped; their pages are let go of after loading and every 20 s.
    pub const RELEASE_MAPPED: u32 = 1 << 0;
    /// Code pages of glacier itself are let go of every 20 s (media_cache.rs).
    pub const RELEASE_CODE: u32 = 1 << 1;

    pub struct Optimization {
        pub mask: u32,
        pub key: &'static str,
        pub label: &'static str,
        pub gives_up: &'static str,
    }

    pub const ALL: &[Optimization] = &[
        Optimization {
            mask: RELEASE_MAPPED,
            key: "release_mapped",
            label: "Release cached files",
            gives_up: "Lets the system drop the pages of cached game files after loading them.",
        },
        Optimization {
            mask: RELEASE_CODE,
            key: "release_code",
            label: "Release code pages",
            gives_up: "Lets the system drop glacier's own code pages that are not in use.",
        },
    ];

    static MASK: AtomicU32 = AtomicU32::new(RELEASE_MAPPED | RELEASE_CODE);

    pub fn set(mask: u32) {
        MASK.store(mask, Ordering::Relaxed);
    }

    pub fn on(mask: u32) -> bool {
        cfg!(feature = "inexact") && MASK.load(Ordering::Relaxed) & mask != 0
    }
}
