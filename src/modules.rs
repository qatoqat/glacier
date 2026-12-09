//! glacier's modules: SWFs it loads over the game while they're wanted, and takes away when
//! not (`ruffle_core::Player::load_module`). They reach the game's AVM1 objects through the
//! `glacier_avm1` bridge (`ruffle_core::avm1_bridge`). Sources and their build: `modules/`.

use std::borrow::Cow;

/// The game's bar beside it, where there's room (the `side_bar` setting).
pub const SIDE_BAR: &[u8] = include_bytes!("../modules/side_bar.swf");

/// Every module: its name and its SWF.
pub const ALL: [(&str, &[u8]); 1] = [("side_bar", SIDE_BAR)];

/// A module's SWF. Test builds take `<name>.swf` from the `GLACIER_MODULES` folder if it's there.
pub fn bytes(name: &str) -> Option<Cow<'static, [u8]>> {
    #[cfg(feature = "devtools")]
    if let Some(bytes) = std::env::var_os("GLACIER_MODULES").and_then(|dir| std::fs::read(std::path::Path::new(&dir).join(format!("{name}.swf"))).ok()) {
        return Some(bytes.into());
    }
    ALL.iter().find(|(n, _)| *n == name).map(|(_, swf)| Cow::Borrowed(*swf))
}

/// Test builds: when the module's file in `GLACIER_MODULES` last changed.
#[cfg(feature = "devtools")]
pub fn changed_at(name: &str) -> Option<std::time::SystemTime> {
    let dir = std::env::var_os("GLACIER_MODULES")?;
    std::fs::metadata(std::path::Path::new(&dir).join(format!("{name}.swf"))).and_then(|m| m.modified()).ok()
}
