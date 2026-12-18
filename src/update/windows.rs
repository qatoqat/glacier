//! The update's files take the place of this program's: Windows lets a running program's file be
//! renamed, though not replaced or deleted.

use anyhow::Context;
use std::io::Read;
use std::path::{Path, PathBuf};

/// The zip's folder: "Glacier" is Glacier on Ruffle's.
const FOLDER: &str = "Glacier Seaweed";
/// Its files, the program first. ANGLE's (OpenGL ES over Direct3D 11) come along when the zip has them:
/// without them glacier still runs, drawing on the CPU.
const FILES: [&str; 6] = ["glacier.exe", "glacier-captcha.exe", "licenses.txt", "libEGL.dll", "libGLESv2.dll", "LICENSE-ANGLE.txt"];
const NEEDED: usize = 3;
const MAX_BYTES: u64 = 200 << 20;

pub fn file() -> Option<&'static str> {
    Some("glacier-seaweed-windows.zip")
}

fn folder() -> anyhow::Result<PathBuf> {
    Ok(std::env::current_exe()?.parent().context("no folder")?.to_owned())
}

pub fn install(file: &Path) -> anyhow::Result<()> {
    replace(file, &folder()?)?;
    _ = std::fs::remove_file(file);
    Ok(())
}

fn replace(zip: &Path, folder: &Path) -> anyhow::Result<()> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
    // All are there before the first is put in place.
    let mut found = Vec::new();
    for (i, name) in FILES.into_iter().enumerate() {
        let mut bytes = Vec::new();
        match zip.by_name(&format!("{FOLDER}/{name}")) {
            Ok(file) => file.take(MAX_BYTES).read_to_end(&mut bytes)?,
            Err(zip::result::ZipError::FileNotFound) if i >= NEEDED => continue,
            Err(e) => return Err(e).with_context(|| format!("the update has no {name}")),
        };
        std::fs::write(folder.join(format!("{name}.new")), bytes).context("can't write to glacier's folder")?;
        found.push(name);
    }
    let mut moved = Vec::new();
    for name in found {
        let (now, new, old) = (folder.join(name), folder.join(format!("{name}.new")), folder.join(format!("{name}.{}.old", std::process::id())));
        let had = now.exists();
        let done = if had { std::fs::rename(&now, &old) } else { Ok(()) };
        if had && done.is_ok() {
            moved.push((old, now.clone()));
        }
        if let Err(e) = done.and_then(|()| std::fs::rename(&new, &now)) {
            for (old, now) in moved {
                _ = std::fs::remove_file(&now);
                _ = std::fs::rename(old, now);
            }
            return Err(e).with_context(|| format!("can't replace {name}"));
        }
    }
    Ok(())
}

/// Starts the new version; this one is to close then.
pub fn restart() -> bool {
    folder().is_ok_and(|folder| crate::command(folder.join(FILES[0])).spawn().is_ok())
}

/// Deletes what updates left: the files of versions that were still running.
pub fn clean_up() {
    if let Ok(folder) = folder() {
        clean(&folder);
    }
}

fn clean(folder: &Path) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let pid = FILES.iter().find_map(|file| name.strip_prefix(file)?.strip_prefix('.')?.strip_suffix(".old"));
        if pid.is_some_and(|pid| pid.parse::<u32>().is_ok()) {
            // Fails while that version still runs.
            _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn files_are_replaced_and_old_ones_go() {
        let folder = std::env::temp_dir().join(format!("glacier-update-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("update.zip");
        let make = |files: &[&str]| {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            for name in files {
                zip.start_file(format!("{FOLDER}/{name}"), zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(b"new").unwrap();
            }
            zip.finish().unwrap();
        };
        std::fs::write(folder.join(FILES[0]), b"old").unwrap();
        make(&FILES[..2]);
        assert!(replace(&path, &folder).is_err());
        assert_eq!(std::fs::read(folder.join(FILES[0])).unwrap(), b"old");
        make(&FILES[..NEEDED]);
        replace(&path, &folder).unwrap();
        assert!(FILES[..NEEDED].iter().all(|name| std::fs::read(folder.join(name)).unwrap() == b"new"));
        assert!(!folder.join(FILES[NEEDED]).exists());
        make(&FILES);
        replace(&path, &folder).unwrap();
        assert!(FILES.iter().all(|name| std::fs::read(folder.join(name)).unwrap() == b"new"));
        std::fs::write(folder.join("mine.old"), b"").unwrap();
        clean(&folder);
        let mut left: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["LICENSE-ANGLE.txt", "glacier-captcha.exe", "glacier.exe", "libEGL.dll", "libGLESv2.dll", "licenses.txt", "mine.old", "update.zip"]);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
