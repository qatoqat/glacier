//! The notices of what the page, or a release of the program, is made of: its crates, Rust's library and Ruffle's font.

use anyhow::{Context, ensure};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

const FONT: &str = "Noto Sans (a subset of it)";
const FONT_COPYRIGHT: &str = "Copyright 2022 The Noto Project Authors (https://github.com/notofonts/latin-greek-cyrillic)";

fn run(program: &str, args: &[&str], here: &Path) -> anyhow::Result<String> {
    let output = Command::new(program).args(args).current_dir(here).output()?;
    ensure!(output.status.success(), "{program}: {}", String::from_utf8_lossy(&output.stderr));
    Ok(String::from_utf8(output.stdout)?)
}

/// The license texts in a folder.
fn notices(folder: &Path) -> anyhow::Result<Vec<String>> {
    let mut found = Vec::new();
    for file in std::fs::read_dir(folder)? {
        let file = file?;
        let name = file.file_name().to_string_lossy().to_uppercase();
        let notice = ["LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE"].iter().any(|n| name.starts_with(n));
        if notice && file.file_type()?.is_file() {
            found.push(String::from_utf8_lossy(&std::fs::read(file.path())?).replace("\r\n", "\n").trim().to_owned());
        }
    }
    Ok(found)
}

/// `here` is the folder of the workspace of `package`, `ruffle` that of Ruffle's checkout.
pub fn text(here: &Path, ruffle: &Path, package: &str, target: &str, extra: &str) -> anyhow::Result<String> {
    let tree = ["tree", "--locked", "-p", package, "--target", target, "-e", "normal", "--prefix", "none", "-f", "{p}"];
    let tree = run("cargo", &tree, here)?;
    // "name v1.2.3 (folder)"
    let used: BTreeSet<(&str, &str)> = tree.lines().filter_map(|l| l.split_once(" v")).map(|(name, v)| (name, v.split(' ').next().unwrap_or(v))).collect();
    let metadata = run("cargo", &["metadata", "--locked", "--format-version", "1", "--filter-platform", target], here)?;
    let metadata: Value = serde_json::from_str(&metadata)?;
    let sysroot = run("rustc", &["--print", "sysroot"], here)?;
    let rust = Path::new(sysroot.trim()).join("share/doc/rust/licenses");
    let general = |name: &str| std::fs::read_to_string(rust.join(name)).with_context(|| format!("Rust's copy of {name}"));

    // Each text once, with all it is for.
    let mut texts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut list = String::new();
    for package in metadata["packages"].as_array().context("packages")? {
        let field = |name: &str| package[name].as_str().unwrap_or_default();
        let (name, version) = (field("name"), field("version"));
        if !used.contains(&(name, version)) || name.starts_with("glacier") {
            continue;
        }
        let title = format!("{name} {version}");
        let license = if name.starts_with("nihav") { "MIT" } else { field("license") };
        list += &format!("{title}: {license}\n");
        let folder = Path::new(field("manifest_path")).parent().context("folder")?;
        // Ruffle's own crates have theirs at its root, others from a repository often at its.
        let ruffle = (package["source"].is_null() && notices(folder)?.is_empty()).then_some(ruffle);
        for folder in ruffle.unwrap_or(folder).ancestors() {
            let found = notices(folder)?;
            let last = !found.is_empty() || ruffle.is_some() || folder.join(".cargo-ok").exists();
            for text in found {
                texts.entry(text).or_default().insert(title.clone());
            }
            if last {
                break;
            }
        }
    }
    let rust = "Rust's standard library, and crates without a text of their own".to_owned();
    for name in ["MIT.txt", "Apache-2.0.txt"] {
        texts.entry(general(name)?.trim().to_owned()).or_default().insert(rust.clone());
    }
    texts.entry(format!("{FONT_COPYRIGHT}\n\n{}", general("OFL-1.1.txt")?.trim())).or_default().insert(FONT.to_owned());

    let mut out = format!(
        "Glacier is unofficial: not affiliated with any organizations. It contains no game files.\n\n\
         It is made with Ruffle (https://ruffle.rs), under the MIT or Apache 2.0 license, and with:\n\n{list}\
         Rust's standard library: MIT OR Apache-2.0\n{FONT}: OFL-1.1\n{extra}"
    );
    for (text, of) in texts {
        let of: Vec<String> = of.into_iter().collect();
        out += &format!("\n{}\nFor {}\n\n{text}\n", "=".repeat(80), of.join(", "));
    }
    Ok(out)
}
