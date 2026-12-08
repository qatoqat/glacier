//! `glacier-captcha <url>`: the sign-in check helper (see glacier's `captcha.rs`).
//!
//! It opens the server's sign-in page in a small app window of the Chromium-based browser that
//! is already installed (Vivaldi, Chromium, Chrome or Brave; `GLACIER_BROWSER` picks one), with a
//! throwaway profile, and talks to it over the Chrome DevTools Protocol. The player solves the
//! check in that window as on the website; the helper only reads the token the page produced,
//! prints `token:…` (or `error:…`) and closes the window. No webview library, GTK or WebKit: the
//! browser runs only while the check is open.
//!
//! Deliberately not sent: `Runtime.enable` (pages can notice it). Reading the result needs only
//! `Runtime.evaluate`.

use serde_json::{Value, json};
use std::io::Write;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// Same page treatment the old webview helper used: show only the sign-in widget and ask the
/// page to show it. The result is left in `window.__glacierCaptcha` for the helper to read.
const SCRIPT: &str = r#"
(() => {
  if (window.__glacierInstalled) return;
  window.__glacierInstalled = true;
  const send = (m) => { window.__glacierCaptcha = m; };
  const dress = () => {
    document.title = "Glacier | sign-in check";
    const style = document.createElement("style");
    style.textContent = `
      html::after { content: "Waiting for the server's sign-in check…"; position: fixed; inset: 0;
        display: flex; align-items: center; justify-content: center; background: #0b2545;
        color: #e8f7fc; font: 16px sans-serif; z-index: 2147483646; }
      #turnstile-widget { position: fixed; left: 50%; top: 62%; transform: translateX(-50%);
        z-index: 2147483647; }
      ruffle-player, ruffle-embed, ruffle-object { display: none !important; }`;
    document.head.appendChild(style);
  };
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", dress);
  else dress();
  let asked = false;
  const started = Date.now();
  const tick = setInterval(() => {
    if (window.captchaToken) {
      clearInterval(tick);
      send("token:" + window.captchaToken);
    } else if (!asked && window.turnstile && typeof window.triggerCaptcha === "function") {
      asked = true;
      window.triggerCaptcha();
    } else if (Date.now() - started > 90000) {
      clearInterval(tick);
      send("error:timed out");
    }
  }, 250);
})();
"#;

const BROWSERS: &[&str] = &[
    "vivaldi-stable",
    "vivaldi",
    "chromium",
    "google-chrome-stable",
    "google-chrome",
    "brave",
    "brave-browser",
];

fn main() {
    let reply = match std::env::args().nth(1) {
        Some(url) => run(&url).unwrap_or_else(|e| format!("error:{e}")),
        None => "error:usage: glacier-captcha <url>".to_owned(),
    };
    println!("{reply}");
    let _ = std::io::stdout().flush();
}

fn run(url: &str) -> anyhow::Result<String> {
    let browser = find_browser().ok_or_else(|| {
        anyhow::anyhow!("no Chromium-based browser found (set GLACIER_BROWSER)")
    })?;
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let profile = base.join(format!("glacier-captcha-{}", std::process::id()));
    std::fs::create_dir_all(&profile)?;
    let mut child = Command::new(&browser)
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg("--remote-debugging-port=0")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-extensions")
        .arg("--window-size=480,360")
        .arg("--app=data:text/html,<title>Glacier | sign-in check</title>")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| anyhow::anyhow!("starting {}: {e}", browser.display()))?;
    let result = drive(&mut child, &profile, url);
    // Let the browser close itself (its helper processes still write to the profile), then force.
    let closing = Instant::now();
    while child.try_wait().ok().flatten().is_none() && closing.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    for _ in 0..10 {
        if std::fs::remove_dir_all(&profile).is_ok() || !profile.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    result
}

fn find_browser() -> Option<PathBuf> {
    if let Some(b) = std::env::var_os("GLACIER_BROWSER") {
        return Some(PathBuf::from(b));
    }
    let path = std::env::var_os("PATH")?;
    BROWSERS.iter().find_map(|name| {
        std::env::split_paths(&path).map(|dir| dir.join(name)).find(|p| p.is_file())
    })
}

fn drive(child: &mut Child, profile: &Path, url: &str) -> anyhow::Result<String> {
    // The browser writes its DevTools port and browser endpoint here once it listens.
    let port_file = profile.join("DevToolsActivePort");
    let started = Instant::now();
    let endpoint = loop {
        if let Ok(text) = std::fs::read_to_string(&port_file) {
            let mut lines = text.lines();
            if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                break format!("ws://127.0.0.1:{port}{path}");
            }
        }
        if child.try_wait()?.is_some() {
            anyhow::bail!("browser exited before it was ready");
        }
        if started.elapsed() > Duration::from_secs(20) {
            anyhow::bail!("browser did not open its DevTools port");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let (socket, _) = tungstenite::connect(endpoint.as_str())?;
    if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    }
    let mut cdp = Cdp { socket, next_id: 0 };

    let targets = cdp.call("Target.getTargets", json!({}), None)?;
    let page = targets["targetInfos"]
        .as_array()
        .and_then(|t| t.iter().find(|t| t["type"] == "page"))
        .and_then(|t| t["targetId"].as_str())
        .ok_or_else(|| anyhow::anyhow!("browser has no page"))?
        .to_owned();
    let attached = cdp.call("Target.attachToTarget", json!({"targetId": page, "flatten": true}), None)?;
    let session = attached["sessionId"].as_str().ok_or_else(|| anyhow::anyhow!("no session"))?.to_owned();
    let s = Some(session.as_str());
    // Page.enable (unlike Runtime.enable) is not visible to the page; without it the script
    // is not run on new documents.
    cdp.call("Page.enable", json!({}), s)?;
    cdp.call("Page.addScriptToEvaluateOnNewDocument", json!({"source": SCRIPT}), s)?;
    cdp.call("Page.navigate", json!({"url": url}), s)?;

    // The page script times out on its own after 90 s; this is only a backstop.
    let deadline = Instant::now() + Duration::from_secs(150);
    // Also installs the script if the page has none yet (it guards against running twice).
    let poll = format!(
        "if (document.readyState !== 'loading' && location.protocol.startsWith('http')) {{ {SCRIPT} }}\nwindow.__glacierCaptcha || ''"
    );
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(500));
        if child.try_wait()?.is_some() {
            return Ok("error:closed".to_owned());
        }
        let r = match cdp.call(
            "Runtime.evaluate",
            json!({"expression": poll, "returnByValue": true}),
            s,
        ) {
            Ok(r) => r,
            // The window was closed (target and session gone) while the browser lingers.
            Err(_) => return Ok("error:closed".to_owned()),
        };
        if let Some(reply) = r["result"]["value"].as_str().filter(|v| !v.is_empty()) {
            let _ = cdp.call("Browser.close", json!({}), None);
            return Ok(reply.to_owned());
        }
    }
    Ok("error:timed out".to_owned())
}

struct Cdp {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    next_id: u64,
}

impl Cdp {
    /// Sends one command and waits for its reply, skipping events and other replies.
    fn call(&mut self, method: &str, params: Value, session: Option<&str>) -> anyhow::Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        let mut msg = json!({"id": id, "method": method, "params": params});
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        self.socket.send(Message::text(msg.to_string()))?;
        loop {
            let Message::Text(text) = self.socket.read()? else { continue };
            let v: Value = serde_json::from_str(&text)?;
            if v["id"] != id {
                continue;
            }
            if let Some(err) = v.get("error") {
                anyhow::bail!("{method}: {}", err["message"].as_str().unwrap_or("failed"));
            }
            return Ok(v["result"].clone());
        }
    }
}
