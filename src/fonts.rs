//! The system clipboard for the movie's text fields, and the cursor the movie shows.
//!
//! On Ruffle this file also gave the movie device fonts from the server's font libraries (Ruffle
//! web's `fontSources`); seaweed does not take device fonts from SWFs yet (SEAWEED.md), so text
//! that asks for a device font gets a system font.

use std::sync::Mutex;

#[cfg(not(target_os = "android"))]
use arboard::Clipboard;

/// Text copied within the game.
#[cfg(target_os = "android")]
#[derive(Default)]
struct Clipboard(String);

#[cfg(target_os = "android")]
impl Clipboard {
    fn new() -> Result<Self, std::convert::Infallible> {
        Ok(Self::default())
    }
    fn get_text(&mut self) -> Result<String, std::convert::Infallible> {
        Ok(self.0.clone())
    }
    fn set_text(&mut self, text: String) -> Result<(), std::convert::Infallible> {
        self.0 = text;
        Ok(())
    }
}

/// Opened on first use.
static CLIPBOARD: Mutex<Option<Clipboard>> = Mutex::new(None);

fn with_clipboard<R>(f: impl FnOnce(&mut Clipboard) -> R) -> Option<R> {
    let mut lock = CLIPBOARD.lock().ok()?;
    if lock.is_none() {
        match Clipboard::new() {
            Ok(c) => *lock = Some(c),
            Err(e) => {
                tracing::warn!("No clipboard: {e}");
                return None;
            }
        }
    }
    lock.as_mut().map(f)
}

/// The system clipboard's text, for a paste into a text field.
pub fn clipboard_text() -> Option<String> {
    with_clipboard(|c| c.get_text().ok()).flatten()
}

/// Puts what a text field copied or cut on the system clipboard.
pub fn set_clipboard_text(text: String) {
    // Flash separates lines with \r; other programs here expect \n.
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if let Some(Err(e)) = with_clipboard(|c| c.set_text(text)) {
        tracing::warn!("Couldn't copy: {e}");
    }
}

/// The cursor the movie shows now: "arrow" or "hand".
#[cfg(feature = "devtools")]
pub fn cursor_name(cursor: seaweed_embed::core::input::Cursor) -> &'static str {
    match cursor {
        seaweed_embed::core::input::Cursor::Arrow => "arrow",
        seaweed_embed::core::input::Cursor::Hand => "hand",
    }
}
