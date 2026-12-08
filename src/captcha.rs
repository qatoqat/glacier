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
        // The helper program sits next to this one.
        let output = std::env::current_exe().and_then(|exe| {
            crate::command(exe.with_file_name("glacier-captcha")).arg(&url).stderr(Stdio::inherit()).output()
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
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err("the sign-in check helper (glacier-captcha) is missing next to glacier: build with the captcha feature".to_owned())
            }
            Err(e) => Err(e.to_string()),
        };
        let _ = proxy.send_event(UserEvent::Captcha(result));
    });
}
