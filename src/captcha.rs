//! Some servers gate login behind a Cloudflare Turnstile token that their own web page
//! produces. The `glacier-captcha` helper opens that page in an app window of the installed
//! browser, lets the widget run there as it would on the website, and we hand the resulting
//! token back to the game.

use crate::app::UserEvent;
#[cfg(not(target_os = "android"))]
use std::process::Stdio;
use winit::event_loop::EventLoopProxy;

/// Shows the page in a window of the app's own.
#[cfg(target_os = "android")]
pub fn request(url: String, _proxy: EventLoopProxy<UserEvent>) {
    crate::android::sign_in(&url, include_str!("captcha.js"));
}

/// Runs the helper in the background and reports the token (or why there is none).
#[cfg(not(target_os = "android"))]
pub fn request(url: String, proxy: EventLoopProxy<UserEvent>) {
    std::thread::spawn(move || {
        let output = std::env::current_exe().map(|exe| helper(&exe)).and_then(|path| {
            match crate::command(&path).arg(&url).stderr(Stdio::inherit()).output() {
                // Named as this program looks for it: glacier-seaweed-captcha when installed.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(std::io::Error::other(format!(
                    "the sign-in check helper ({}) is missing next to this program: build with the captcha feature",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ))),
                output => output,
            }
        });
        let result = match output {
            Ok(output) => {
                let text = String::from_utf8_lossy(&output.stdout);
                let line = text.lines().last().unwrap_or("error:helper exited").to_owned();
                match line.strip_prefix("token:") {
                    Some(token) => Ok(token.to_owned()),
                    None => Err(line.trim_start_matches("error:").to_owned()),
                }
            }
            Err(e) => Err(e.to_string()),
        };
        let _ = proxy.send_event(UserEvent::Captcha(result));
    });
}

/// The helper sits next to this program, named after it: glacier-seaweed's is glacier-seaweed-captcha
/// (installed beside Glacier on Ruffle's glacier and glacier-captcha), glacier.exe's glacier-captcha.exe.
#[cfg(not(target_os = "android"))]
fn helper(exe: &std::path::Path) -> std::path::PathBuf {
    let stem = exe.file_stem().map_or("glacier".into(), |stem| stem.to_string_lossy());
    let mut name = std::ffi::OsString::from(format!("{stem}-captcha"));
    if let Some(extension) = exe.extension() {
        name.push(".");
        name.push(extension);
    }
    exe.with_file_name(name)
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use std::path::Path;

    #[test]
    fn helper_is_named_after_the_program() {
        assert_eq!(super::helper(Path::new("/usr/bin/glacier-seaweed")), Path::new("/usr/bin/glacier-seaweed-captcha"));
        assert_eq!(super::helper(Path::new("/usr/bin/glacier")), Path::new("/usr/bin/glacier-captcha"));
        assert_eq!(super::helper(Path::new("C:/Glacier Seaweed/glacier.exe")), Path::new("C:/Glacier Seaweed/glacier-captcha.exe"));
    }
}
