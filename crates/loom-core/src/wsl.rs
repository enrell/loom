//! Running inside WSL: the library is shared with Windows, so the paths in
//! it are Windows paths. This module translates them to the paths the
//! distribution sees, and back.
//!
//! WSL mounts the Windows drives under `/mnt/<letter>` (`/mnt/c/Users/me`).
//! A path that is already a Linux path is left alone.

use std::path::{Path, PathBuf};

/// Whether this program runs inside a WSL distribution.
///
/// A Windows build does not, even when WSL started it. WSL copies
/// `WSL_DISTRO_NAME` into that process, and treating the copy as WSL makes
/// `loom nexus login` launch another `loom.exe`, which does the same.
pub fn inside() -> bool {
    if cfg!(windows) {
        return false;
    }
    if std::env::var_os("WSL_DISTRO_NAME").is_some() {
        return true;
    }
    std::fs::read_to_string("/proc/sys/kernel/osrelease").is_ok_and(|s| s.to_ascii_lowercase().contains("microsoft"))
}

/// `C:\Games\Skyrim` → `/mnt/c/Games/Skyrim`. Linux paths stay as they are.
pub fn to_linux(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    let Some(rest) = drive_prefix(&text) else { return path.to_path_buf() };
    let rest = rest.trim_start_matches(['\\', '/']).replace('\\', "/");
    if rest.is_empty() {
        PathBuf::from(format!("/mnt/{}", text.as_bytes()[0].to_ascii_lowercase() as char))
    } else {
        PathBuf::from(format!("/mnt/{}/{}", text.as_bytes()[0].to_ascii_lowercase() as char, rest))
    }
}

/// `/mnt/c/Games/Skyrim` → `C:\Games\Skyrim`. Linux paths that are not on a
/// mounted Windows drive stay as they are.
pub fn to_windows(path: &Path) -> PathBuf {
    let text = path.to_string_lossy().replace('\\', "/");
    let Some(rest) = text.strip_prefix("/mnt/") else { return path.to_path_buf() };
    let (letter, rest) = rest.split_at(rest.char_indices().nth(1).map_or(rest.len(), |(i, _)| i));
    if letter.len() != 1 || !letter.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return path.to_path_buf();
    }
    let letter = letter.to_ascii_uppercase();
    if rest.is_empty() {
        PathBuf::from(format!("{letter}:\\"))
    } else {
        PathBuf::from(format!("{letter}:\\{}", rest.trim_start_matches('/').replace('/', "\\")))
    }
}

/// The `C:` of `C:\Games`, when the path starts with a drive letter.
fn drive_prefix(text: &str) -> Option<&str> {
    let b = text.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' { Some(&text[2..]) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_windows_build_is_never_inside_wsl() {
        assert!(!inside(), "WSL_DISTRO_NAME is inherited by a Windows process WSL starts");
    }

    #[test]
    fn windows_paths_become_mounted_drives() {
        assert_eq!(to_linux(Path::new(r"C:\Users\me")), PathBuf::from("/mnt/c/Users/me"));
        assert_eq!(to_linux(Path::new(r"d:\Games")), PathBuf::from("/mnt/d/Games"));
        assert_eq!(to_linux(Path::new(r"C:/Games/Skyrim")), PathBuf::from("/mnt/c/Games/Skyrim"));
        assert_eq!(to_linux(Path::new(r"C:\")), PathBuf::from("/mnt/c"));
    }

    #[test]
    fn linux_paths_stay_as_they_are() {
        assert_eq!(to_linux(Path::new("/home/me")), PathBuf::from("/home/me"));
        assert_eq!(to_linux(Path::new("/mnt/c/Users/me")), PathBuf::from("/mnt/c/Users/me"));
    }

    #[test]
    fn and_back_again() {
        for win in [r"C:\Users\me\Games\Skyrim", r"D:\Games", r"E:\"] {
            let linux = to_linux(Path::new(win));
            assert_eq!(to_windows(&linux), PathBuf::from(win), "{win} -> {linux:?}");
        }
        assert_eq!(to_windows(Path::new("/home/me")), PathBuf::from("/home/me"));
        assert_eq!(to_windows(Path::new("/mnt/x/Users")), PathBuf::from(r"X:\Users"));
    }
}
