//! What glacier takes from its engine, seaweed, under the names the rest of glacier uses.

/// A value ExternalInterface carries (seaweed's `ExtValue`: Undefined, Null, Bool, Number,
/// String, List, Object, as Ruffle's was).
pub use seaweed_embed::ExtValue as Value;

/// A body shared without copying (a memory-mapped cached SWF) until the engine takes it.
#[derive(Clone)]
pub struct SwfBytes(std::sync::Arc<dyn AsRef<[u8]> + Send + Sync>);

impl SwfBytes {
    pub fn new(data: impl AsRef<[u8]> + Send + Sync + 'static) -> Self {
        Self(std::sync::Arc::new(data))
    }

    pub fn to_vec(&self) -> Vec<u8> {
        (*self.0).as_ref().to_vec()
    }
}

/// A memory-mapped file's bytes.
struct Mapped(std::sync::Arc<memmap2::Mmap>);

impl AsRef<[u8]> for Mapped {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl SwfBytes {
    pub fn mapped(map: std::sync::Arc<memmap2::Mmap>) -> Self {
        Self::new(Mapped(map))
    }
}

impl From<Vec<u8>> for SwfBytes {
    fn from(bytes: Vec<u8>) -> Self {
        Self::new(bytes)
    }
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
