//! `cargo run` (in glacier/web): builds the page (`page`, with the engine of ../../ruffle) to
//! WebAssembly, makes its JavaScript glue with wasm-bindgen (as a library: no Node, npm or installed
//! tools) and writes all of it into `dist/`, plain files for any web server and folder, then serves
//! that on 127.0.0.1:8890 (`PORT` for another), at / and at /app/glacier/, with seaweed's page
//! (../../glacier-seaweed/web/dist, where it was built) under seaweed/ as on the site. `cargo run --
//! build` only builds, `cargo run -- serve` only serves.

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
/// seaweed's page, in the folder of this page the top bar's switch goes to, and where the
/// glacier-seaweed worktree builds it next to this one.
const SEAWEED: &str = "seaweed/";
const SEAWEED_DIST: &str = "../../glacier-seaweed/web/dist";
/// As upstream's `web/packages/core/tools/build_wasm.ts` builds its main module, with the stack
/// `ruffle_web`'s build script asks for.
const RUSTFLAGS: &str = "--cfg=web_sys_unstable_apis --cfg=getrandom_backend=\"wasm_js\" \
    -C link-arg=-zstack-size=2000000 -C target-feature=+bulk-memory,+simd128,+nontrapping-fptoint,+sign-ext,+reference-types";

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
            Ok(std::fs::write(file, licenses::text(&here.join(folder), &here.join("../../ruffle"), package, target, "")?)?)
        }
        Some(other) => anyhow::bail!("unknown command {other} (build, serve, licenses SYSTEM FILE, or none for the first two)"),
    }
}

fn build(here: &Path, dist: &Path) -> anyhow::Result<()> {
    ensure!(here.join("../../ruffle").is_dir(), "no ruffle checkout next to glacier");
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
    // The page's own policy lets no script in it run, so a file starts the module. Who chose
    // seaweed's page last (the top bar's switch, page/src/lib.rs) goes on to it, `seaweed/` next
    // to this one, before this one's engine loads. `player=ruffle` in the address stays here and
    // forgets that choice: the way back when seaweed's page can't start (its own switch is in its
    // wasm), which that page's loading message links to.
    let start = format!("start-{:016x}.js", hasher.finish());
    let script = format!(
        "let player;\ntry {{ player = localStorage.getItem(\"glacier.player\"); }} catch {{}}\n\
         if (/[?&]player=ruffle(&|$)/.test(location.search)) {{ player = \"ruffle\"; try {{ localStorage.setItem(\"glacier.player\", player); }} catch {{}} }}\n\
         if (player === \"seaweed\") location.replace(\"seaweed/\" + location.search + location.hash);\n\
         else import(\"./{name}.js\").then((page) => page.default());\n"
    );
    std::fs::write(dist.join(&start), script)?;
    // For the menu, in ms as scripts count time.
    let built = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis();
    let version = MANIFEST.lines().find_map(|line| line.strip_prefix("version = \"")?.strip_suffix('"')).unwrap_or_default();
    let icon = base64::prelude::BASE64_STANDARD.encode(ICON);
    std::fs::write(dist.join("index.html"), PAGE.replace("{icon}", &icon).replace("{script}", &start).replace("{built}", &built.to_string()).replace("{version}", version))?;
    std::fs::write(dist.join("licenses.txt"), licenses::text(here, &here.join("../../ruffle"), "glacier-page", "wasm32-unknown-unknown", "")?)?;

    let mut total = 0;
    for file in std::fs::read_dir(dist)? {
        let path = file?.path();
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
    // dist is in web/, as the folder seaweed's is in.
    let seaweed = dist.join("..").join(SEAWEED_DIST);
    let (dist, name) = match name.strip_prefix(SEAWEED) {
        Some(name) => match name.strip_prefix("fonts/") {
            Some(font) => (seaweed.join("fonts"), font),
            None => (seaweed, name),
        },
        None => (dist.to_owned(), name),
    };
    let name = if name.is_empty() { "index.html" } else { name };
    // Only names found in the folder, so no path from a request reaches the disk.
    let file = std::fs::read_dir(&dist).ok().and_then(|mut files| files.find_map(|f| f.ok().filter(|f| f.file_name() == name)));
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
