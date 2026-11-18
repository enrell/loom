//! Small filesystem helpers.

use std::io::{self, Write};
use std::path::Path;

/// Whether `path` is inside a WSL distribution (`\\wsl.localhost\…`, `\\wsl$\…`).
pub fn is_wsl_path(path: &Path) -> bool {
    path.to_string_lossy().to_ascii_lowercase().starts_with(r"\\wsl")
}

/// Whether `path` is a file, or a link to one. A link inside WSL points at a
/// Linux path, which Windows can't follow — but it can see the link.
pub fn is_file_or_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() || m.is_symlink())
}

/// Writes via a temporary sibling + rename, so readers never see half a file.
/// A file that already exists inside WSL is rewritten in place instead: a
/// rename would replace its owner and permissions (agents keep private
/// settings there) with ones Windows chooses.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if is_wsl_path(path) && path.is_file() {
        return std::fs::write(path, bytes);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

/// Recursively copies `src` into `dst` (regular files and directories only).
pub fn copy_tree(src: &Path, dst: &Path) -> io::Result<u64> {
    std::fs::create_dir_all(dst)?;
    let mut n = 0;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ft = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ft.is_dir() {
            n += copy_tree(&entry.path(), &to)?;
        } else if ft.is_file() {
            std::fs::copy(entry.path(), &to)?;
            n += 1;
        }
    }
    Ok(n)
}

/// Every regular file below `dir`, as `/`-separated paths relative to it, sorted.
pub fn walk_files(dir: &Path) -> io::Result<Vec<String>> {
    fn go(base: &Path, dir: &Path, out: &mut Vec<String>) -> io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let ft = entry.file_type()?;
            if ft.is_dir() {
                go(base, &entry.path(), out)?;
            } else if ft.is_file() {
                let rel = entry.path().strip_prefix(base).expect("below base").to_string_lossy().replace('\\', "/");
                out.push(rel);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    if dir.is_dir() {
        go(dir, dir, &mut out)?;
    }
    out.sort();
    Ok(out)
}

/// How many regular files are below `dir` and their total size in bytes.
/// Sizes come from the directory listing (no per-file `stat` on Windows),
/// so this stays fast on mods with tens of thousands of files.
pub fn file_stats(dir: &Path) -> (usize, u64) {
    fn go(dir: &Path, n: &mut usize, bytes: &mut u64) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() {
                go(&entry.path(), n, bytes);
            } else if ft.is_file() {
                *n += 1;
                *bytes += entry.metadata().map_or(0, |m| m.len());
            }
        }
    }
    let (mut n, mut bytes) = (0, 0);
    go(dir, &mut n, &mut bytes);
    (n, bytes)
}

/// Total size in bytes of the files below `dir`.
pub fn dir_size(dir: &Path) -> u64 {
    file_stats(dir).1
}

/// Whether there is at least one regular file below `dir`. Stops at the first.
pub fn has_files(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    entries.flatten().any(|e| e.file_type().is_ok_and(|ft| ft.is_file() || (ft.is_dir() && has_files(&e.path()))))
}

/// Free bytes on the drive holding `path`, when it can be told.
pub fn free_space(path: &Path) -> Option<u64> {
    let abs = std::path::absolute(path).ok()?;
    let disks = sysinfo::Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .filter(|d| abs.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(sysinfo::Disk::available_space)
}
