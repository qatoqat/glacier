//! `cargo run` (in glacier/web): builds the page (`page`, with seaweed's web player, ../../seaweed) to
//! WebAssembly, makes its JavaScript glue with wasm-bindgen (as a library: no Node, npm or installed
//! tools) and writes all of it into `dist/`, plain files for any web server and folder, then serves
//! that on 127.0.0.1:8890 (`PORT` for another), at / and at /app/glacier/. `cargo run -- build` only
//! builds, `cargo run -- serve` only serves.

mod licenses;

use anyhow::{Context, ensure};
use base64::Engine;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tiny_http::{Header, Request, Response, Server};

const PROFILE: &str = "dist";
const PAGE: &str = include_str!("../index.html");
/// Its first `version` is glacier's.
const MANIFEST: &str = include_str!("../../Cargo.toml");
const ICON: &str = include_str!("../icon.svg");
/// Where the page will be on its site; served there too, to try it.
const FOLDER: &str = "/app/glacier/";
/// As seaweed-web-serve builds seaweed's page: SIMD besides the default target features (bulk memory,
/// sign extension, non-trapping float conversion, reference types), which every current browser has.
const RUSTFLAGS: &str = "-C target-feature=+simd128";

fn main() -> anyhow::Result<()> {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dist = here.join("dist");
    let command = std::env::args().nth(1);
    match command.as_deref() {
        None => {
            build(here, &dist)?;
            serve(&dist)
        }
        Some("build") => build(here, &dist),
        Some("serve") => serve(&dist),
        // A release's notices (release/build.sh).
        Some("licenses") => {
            let mut args = std::env::args().skip(2);
            let (system, file) = (args.next().context("licenses SYSTEM FILE")?, args.next().context("licenses SYSTEM FILE")?);
            let (folder, package, target) = match system.as_str() {
                "linux" => ("..", "glacier", "x86_64-unknown-linux-gnu"),
                "windows" => ("..", "glacier", "x86_64-pc-windows-msvc"),
                "android" => ("../android", "glacier-android", "aarch64-linux-android"),
                other => anyhow::bail!("licenses for {other}?"),
            };
            // The seaweed the program is built with (Cargo.toml's ../seaweed-merged): the only one
            // release/build.sh's container has.
            Ok(std::fs::write(file, licenses::text(&here.join(folder), &here.join("../../seaweed-merged"), package, target, "")?)?)
        }
        Some(other) => anyhow::bail!("unknown command {other} (build, serve, licenses SYSTEM FILE, or none for the first two)"),
    }
}

fn build(here: &Path, dist: &Path) -> anyhow::Result<()> {
    let seaweed = here.join("../../seaweed");
    ensure!(seaweed.is_dir(), "no seaweed checkout next to glacier");
    let target = std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| here.join("target"), PathBuf::from);
    let target = std::path::absolute(target)?;
    // This machine's build lock (no more builds at once than it can take), where there is one.
    let mut cargo = if on_path("buildlock") { Command::new("buildlock") } else { Command::new("env") };
    // No folder names of this computer in the page (panic messages name source files).
    let home = PathBuf::from(std::env::var_os("HOME").context("HOME")?);
    let registry = std::env::var_os("CARGO_HOME").map_or_else(|| home.join(".cargo"), PathBuf::from);
    let sources = std::path::absolute(here.join("../.."))?.canonicalize()?;
    let mut flags: Vec<String> = RUSTFLAGS.split_whitespace().map(String::from).collect();
    for (folder, name) in [(&home, "home"), (&registry, "cargo"), (&sources, "src")] {
        flags.push(format!("--remap-path-prefix={}={name}", folder.display()));
    }
    let status = cargo
        .args(["cargo", "build", "--locked", "-p", "glacier-page"])
        .args(["--target", "wasm32-unknown-unknown", "--profile", PROFILE])
        .current_dir(here)
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
        .status()?;
    ensure!(status.success(), "building the page: {status}");

    let wasm = target.join("wasm32-unknown-unknown").join(PROFILE).join("glacier_page.wasm");
    // New names for a new build, so a browser never mixes it with files it kept from an old one.
    let mut hasher = DefaultHasher::new();
    std::fs::read(&wasm)?.hash(&mut hasher);
    let name = format!("glacier-{:016x}", hasher.finish());
    if dist.exists() {
        std::fs::remove_dir_all(dist)?;
    }
    std::fs::create_dir_all(dist)?;
    wasm_bindgen_cli_support::Bindgen::new()
        .input_path(wasm)
        .out_name(&name)
        .web(true)?
        .omit_default_module_path(false)
        .typescript(false)
        .remove_name_section(true)
        .remove_producers_section(true)
        .generate(dist)?;
    // The page's own policy lets no script in it run, so a file starts the module. Never take
    // main's start script here in a merge: it goes on to `seaweed/`, from this page that is
    // seaweed/seaweed/, a missing page.
    let start = format!("start-{:016x}.js", hasher.finish());
    std::fs::write(dist.join(&start), format!("import start from \"./{name}.js\";\nstart();\n"))?;
    // For the menu, in ms as scripts count time.
    let built = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis();
    let version = MANIFEST.lines().find_map(|line| line.strip_prefix("version = \"")?.strip_suffix('"')).unwrap_or_default();
    let icon = base64::prelude::BASE64_STANDARD.encode(ICON);
    std::fs::write(dist.join("index.html"), PAGE.replace("{icon}", &icon).replace("{script}", &start).replace("{built}", &built.to_string()).replace("{version}", version))?;
    std::fs::write(dist.join("licenses.txt"), licenses::text(here, &seaweed, "glacier-page", "wasm32-unknown-unknown", "")?)?;
    // seaweed's fallback fonts for device text, which the page fetches from `fonts/`.
    std::fs::create_dir_all(dist.join("fonts"))?;
    for font in std::fs::read_dir(seaweed.join("crates/seaweed-web/fonts"))? {
        let font = font?;
        std::fs::copy(font.path(), dist.join("fonts").join(font.file_name()))?;
    }

    let mut total = 0;
    let fonts = std::fs::read_dir(dist.join("fonts"))?;
    for file in std::fs::read_dir(dist)?.chain(fonts) {
        let path = file?.path();
        if path.is_dir() {
            continue;
        }
        let data = std::fs::read(&path)?;
        let home = home.as_os_str().as_encoded_bytes();
        ensure!(!data.windows(home.len()).any(|w| w == home), "{} names this computer's home folder", path.display());
        println!("{:>10}  {}", data.len(), path.display());
        total += data.len();
    }
    println!("{:>10}  in all", total);
    Ok(())
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
}

fn serve(dist: &Path) -> anyhow::Result<()> {
    let port: u16 = std::env::var("PORT").map_or(Ok(8890), |p| p.parse()).context("PORT")?;
    let mut listening = false;
    loop {
        // This machine only.
        let server = match Server::http(("127.0.0.1", port)) {
            Ok(server) => server,
            Err(e) if !listening => anyhow::bail!("port {port}: {e}"),
            Err(e) => {
                eprintln!("port {port}: {e}, trying again");
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        if !listening {
            println!("Play at http://127.0.0.1:{port}/");
            println!("As on its site: http://127.0.0.1:{port}{FOLDER}?public");
        }
        listening = true;
        // tiny_http stops for good at the first connection it fails to accept (one dropped early
        // is enough): start over then.
        loop {
            match server.recv() {
                Ok(request) => answer(request, dist),
                Err(e) => {
                    eprintln!("connection failed: {e}");
                    break;
                }
            }
        }
    }
}

fn answer(request: Request, dist: &Path) {
    let url = request.url().to_owned();
    let path = url.split('?').next().unwrap_or_default();
    let name = path.strip_prefix(FOLDER).or(path.strip_prefix('/')).unwrap_or_default();
    let name = if name.is_empty() { "index.html" } else { name };
    // Only names found in the folder (or its fonts folder), so no path from a request reaches the disk.
    let (folder, name) = match name.strip_prefix("fonts/") {
        Some(font) => (dist.join("fonts"), font),
        None => (dist.to_owned(), name),
    };
    let file = std::fs::read_dir(folder).ok().and_then(|mut files| files.find_map(|f| f.ok().filter(|f| f.file_name() == name)));
    let Some(file) = file else {
        let _ = request.respond(Response::from_string("Not found").with_status_code(404));
        return;
    };
    let kind = match name.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("wasm") => "application/wasm",
        Some("ttf") => "font/ttf",
        _ => "text/plain; charset=utf-8",
    };
    // The browser may be gone by now: nothing to do about a failed answer.
    let _ = match std::fs::read(file.path()) {
        Ok(data) => request.respond(
            Response::from_data(data)
                .with_header(Header::from_bytes("Content-Type", kind).expect("valid header"))
                // A rebuilt engine shows on the next reload.
                .with_header(Header::from_bytes("Cache-Control", "no-cache").expect("valid header")),
        ),
        Err(e) => request.respond(Response::from_string(format!("{name}: {e}")).with_status_code(500)),
    };
}
