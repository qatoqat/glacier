//! Device fonts from server font libraries (Ruffle web's `fontSources`), registered lazily:
//! Ruffle asks for a device font the first time a text field uses it, and only then is that
//! one font parsed. Registering a whole library up front costs ~60 MB of glyph shapes.

use ruffle_core::backend::ui::{
    DialogResultFuture, FileFilter, FontDefinition, FullscreenError, LanguageIdentifier,
    MouseCursor, MultiDialogResultFuture, NullUiBackend, UiBackend,
};
use ruffle_core::font::{FontFileData, FontQuery};
use ruffle_core::tag_utils::{SwfBytes, SwfSlice};
use ruffle_core::swf;
use url::Url;
use std::sync::atomic::{AtomicU8, Ordering};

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

/// The cursor the movie last asked for (see `cursor_name`).
static CURSOR: AtomicU8 = AtomicU8::new(0);

/// The cursor the movie shows now: "arrow", "hand", "ibeam" or "grab".
#[cfg(feature = "devtools")]
pub fn cursor_name() -> &'static str {
    ["arrow", "hand", "ibeam", "grab"][usize::from(CURSOR.load(Ordering::Relaxed)).min(3)]
}

/// Ruffle's no-op UI backend, plus device fonts looked up in decompressed font-library SWFs
/// and the system clipboard for text fields' copy, cut and paste.
pub struct FontUi {
    inner: NullUiBackend,
    /// The font library SWFs as given (compressed); a matched font's library is inflated again to parse it.
    libraries: Vec<Vec<u8>>,
    /// Per font tag: library, tag code, lowercase name and body range in the inflated library, built on first lookup.
    index: std::sync::OnceLock<Vec<(usize, u16, String, std::ops::Range<usize>)>>,
    /// Opened on first use.
    clipboard: Option<Clipboard>,
    /// Told when the root movie couldn't load (see `on_failure`).
    failed: Option<Box<dyn Fn()>>,
}

impl FontUi {
    pub fn new(libraries: Vec<Vec<u8>>) -> Self {
        Self { inner: NullUiBackend::new(), libraries, index: Default::default(), clipboard: None, failed: None }
    }

    /// Runs `failed` when the root movie can't be loaded (a multiplayer game's, whose blank screen
    /// would have no way out).
    pub fn on_failure(self, failed: impl Fn() + 'static) -> Self {
        Self { failed: Some(Box::new(failed)), ..self }
    }

    fn index(&self) -> &[(usize, u16, String, std::ops::Range<usize>)] {
        self.index.get_or_init(|| {
            let mut index = Vec::new();
            for (i, library) in self.libraries.iter().enumerate() {
                let Ok(library) = swf::decompress_swf(&library[..]) else { continue };
                let version = library.header.version();
                let encoding = swf::SwfStr::encoding_for_version(version);
                let data = &library.data[..];
                let mut reader = swf::read::Reader::new(data, version);
                while let Ok((code, length)) = reader.read_tag_code_and_length() {
                    let rest = *reader.get_mut();
                    let Some(body) = rest.get(..length) else { break };
                    *reader.get_mut() = &rest[length..];
                    let start = data.len() - rest.len();
                    // DefineFont2/3: id, flags, language, length-prefixed name; DefineFont4: id, flags, null-terminated name.
                    let name = match code {
                        48 | 75 => body.get(5..).zip(body.get(4)).and_then(|(b, &n)| b.get(..usize::from(n))),
                        91 => body.get(3..).map(|b| b.split(|&c| c == 0).next().unwrap_or(b)),
                        _ => None,
                    };
                    if let Some(name) = name {
                        let name = swf::SwfStr::from_bytes(name).to_str_lossy(encoding).trim_end_matches('\0').to_lowercase();
                        index.push((i, code, name, start..start + length));
                    }
                }
            }
            index
        })
    }

    fn clipboard(&mut self) -> Option<&mut Clipboard> {
        if self.clipboard.is_none() {
            match Clipboard::new() {
                Ok(clipboard) => self.clipboard = Some(clipboard),
                Err(e) => tracing::warn!("No clipboard: {e}"),
            }
        }
        self.clipboard.as_mut()
    }
}

/// Libraries name fonts `_cpBurbankSmall`; text fields ask for `cpBurbankSmall`.
fn matches(font_name: &str, wanted: &str) -> bool {
    let name = font_name.to_lowercase();
    name == wanted || name.strip_prefix('_') == Some(wanted)
}

impl UiBackend for FontUi {
    fn load_device_font(&self, query: &FontQuery, register: &mut dyn FnMut(FontDefinition)) {
        for (i, code, name, range) in self.index() {
            if !matches(name, &query.lowercase_name) {
                continue;
            }
            let Ok(library) = swf::decompress_swf(&self.libraries[*i][..]) else { continue };
            let version = library.header.version();
            let encoding = swf::SwfStr::encoding_for_version(version);
            let mut tag = swf::read::Reader::new(&library.data[range.clone()], version);
            // Glyphs are kept as ranges of one copy of the tag body, not parsed outlines or a copy each.
            match *code {
                48 | 75 => {
                    let body = SwfSlice::new(SwfBytes::from(library.data[range.clone()].to_vec()), version);
                    let mut tag = swf::read::Reader::new(body.data(), version);
                    let Ok(mut font) = tag.read_define_font_2_ranges(if *code == 48 { 2 } else { 3 }) else { continue };
                    font.name = swf::SwfStr::from_utf8_str(&query.name);
                    register(FontDefinition::SwfTag(font, encoding, Some(body.clone())));
                }
                _ => {
                    let Ok(font) = tag.read_define_font_4() else { continue };
                    if let Some(data) = font.data {
                        register(FontDefinition::FontFile {
                            name: query.name.clone(),
                            is_bold: font.is_bold,
                            is_italic: font.is_italic,
                            // Clippy suggests borrowing, which does not compile (rust-clippy#15252).
                            #[expect(clippy::unnecessary_to_owned)]
                            data: FontFileData::new(data.to_vec()),
                            index: 0,
                        });
                    }
                }
            }
        }
    }

    fn sort_device_fonts(&self, query: &FontQuery, register: &mut dyn FnMut(FontDefinition)) -> Vec<FontQuery> {
        self.inner.sort_device_fonts(query, register)
    }

    fn mouse_visible(&self) -> bool {
        self.inner.mouse_visible()
    }

    fn set_mouse_visible(&mut self, visible: bool) {
        self.inner.set_mouse_visible(visible);
    }

    fn set_mouse_cursor(&mut self, cursor: MouseCursor) {
        let index = match cursor {
            MouseCursor::Arrow => 0,
            MouseCursor::Hand => 1,
            MouseCursor::IBeam => 2,
            MouseCursor::Grab => 3,
        };
        CURSOR.store(index, Ordering::Relaxed);
        self.inner.set_mouse_cursor(cursor);
    }

    fn clipboard_content(&mut self) -> String {
        self.clipboard().and_then(|c| c.get_text().ok()).unwrap_or_default()
    }

    fn set_clipboard_content(&mut self, content: String) {
        // Flash separates lines with \r; other programs here expect \n.
        let content = content.replace("\r\n", "\n").replace('\r', "\n");
        if let Some(Err(e)) = self.clipboard().map(|c| c.set_text(content)) {
            tracing::warn!("Couldn't copy: {e}");
        }
    }

    fn set_fullscreen(&mut self, is_full: bool) -> Result<(), FullscreenError> {
        self.inner.set_fullscreen(is_full)
    }

    fn display_root_movie_download_failed_message(&self, invalid_swf: bool, fetch_error: String) {
        tracing::error!("Couldn't load the movie (invalid SWF: {invalid_swf}): {fetch_error}");
        if let Some(failed) = &self.failed {
            failed();
        }
    }

    fn message(&self, message: &str) {
        tracing::warn!("{message}");
    }

    fn open_virtual_keyboard(&self) {
        #[cfg(target_os = "android")]
        crate::android::want_keyboard(true);
    }

    fn close_virtual_keyboard(&self) {
        #[cfg(target_os = "android")]
        crate::android::want_keyboard(false);
    }

    fn language(&self) -> LanguageIdentifier {
        self.inner.language()
    }

    fn display_unsupported_video(&self, url: Url) {
        tracing::warn!("Unsupported video: {url}");
    }

    fn display_file_open_dialog(&mut self, filters: Vec<FileFilter>) -> Option<DialogResultFuture> {
        self.inner.display_file_open_dialog(filters)
    }

    fn display_file_open_dialog_multiple(&mut self, filters: Vec<FileFilter>) -> Option<MultiDialogResultFuture> {
        self.inner.display_file_open_dialog_multiple(filters)
    }

    fn display_file_save_dialog(&mut self, file_name: String, domain: String) -> Option<DialogResultFuture> {
        self.inner.display_file_save_dialog(file_name, domain)
    }

    fn close_file_dialog(&mut self) {
        self.inner.close_file_dialog();
    }
}
