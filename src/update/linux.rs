//! The system's package manager installs the update, as root: the desktop asks for the password.

use anyhow::Context;
use std::path::Path;

const PROGRAM: &str = "/usr/bin/glacier";

struct Package {
    file: &'static str,
    command: &'static [&'static str],
}

const DEB: Package = Package { file: "glacier-debian-ubuntu.deb", command: &["/usr/bin/apt-get", "install", "-y"] };
const ARCH: Package = Package { file: "glacier-arch.pkg.tar.zst", command: &["/usr/bin/pacman", "-U", "--noconfirm"] };

/// The package glacier was installed with.
fn package() -> Option<&'static Package> {
    if Path::new("/var/lib/dpkg/info/glacier.list").exists() {
        return Some(&DEB);
    }
    let mut installed = std::fs::read_dir("/var/lib/pacman/local").into_iter().flatten().flatten();
    if installed.any(|entry| entry.file_name().to_string_lossy().starts_with("glacier-client-")) {
        return Some(&ARCH);
    }
    // Tests put a pkexec of their own in PATH.
    super::test_server().map(|_| &DEB)
}

pub fn file() -> Option<&'static str> {
    package().map(|package| package.file)
}

pub fn install(file: &Path) -> anyhow::Result<()> {
    let package = package().context("glacier's package is gone")?;
    let output = crate::command("pkexec").args(package.command).arg(file).stdin(std::process::Stdio::null()).output();
    let output = output.context("pkexec, which asks for the password, isn't there")?;
    _ = std::fs::remove_file(file);
    match output.status.code() {
        Some(0) => Ok(()),
        Some(126 | 127) => anyhow::bail!("no permission to install it"),
        _ => {
            let error = String::from_utf8_lossy(&output.stderr);
            tracing::warn!("{}: {error}", package.command[0]);
            anyhow::bail!("{}", error.lines().rfind(|line| !line.trim().is_empty()).unwrap_or("the package manager failed"))
        }
    }
}

/// Starts the new version; this one is to close then.
pub fn restart() -> bool {
    crate::command(PROGRAM).spawn().is_ok()
}

pub fn clean_up() {}
