//! What the shared settings (../../src/settings.rs) take from the desktop's `player` module.

use seaweed_embed::Rgba;

/// The colour outside the stage (the client's own outer border's light blue by default).
pub fn letterbox(color: u32) -> Rgba {
    Rgba::new((color >> 16) as u8, (color >> 8) as u8, color as u8, 255)
}
