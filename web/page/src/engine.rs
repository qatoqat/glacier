//! What the shared desktop files take from glacier's `engine` module (../../src/engine.rs), as
//! the page has it.

/// A value ExternalInterface carries.
pub use seaweed_embed::ExtValue as Value;

/// glacier's optional optimizations (Settings > Misc > Engine): on the desktop they release
/// cached files' and code pages, which a page has none of.
pub mod inexact {
    pub struct Optimization {
        pub mask: u32,
        pub key: &'static str,
        pub label: &'static str,
        pub gives_up: &'static str,
    }

    pub const ALL: &[Optimization] = &[];

    pub fn set(_mask: u32) {}
}
