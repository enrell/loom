//! Windows games on Linux: Steam's Proton, the game's prefix, and the
//! Steam Linux Runtime container Proton runs in.
//!
//! A Steam game installed at `<library>/steamapps/common/<installdir>` has its
//! Wine prefix at `<library>/steamapps/compatdata/<appid>/pfx`. Its Windows
//! user folders (`AppData\Local`, `Documents\My Games`) live under
//! `pfx/drive_c/users/steamuser`, which is where the game reads `Plugins.txt`
//! and writes its logs. Programs started there see Linux paths through Wine's
//! `Z:` drive (`Z:\home\me\...`), and the prefix's own `C:` drive.
//!
//! Loom starts a program the way Steam does: the Steam Linux Runtime entry
//! point, then `proton waitforexitandrun <exe>`. That returns only when every
//! Windows process in the prefix has exited, so a launcher (a script
//! extender's loader) that starts the game and quits is waited for too.
//!
//! Everything here is plain file reading, so it compiles and is tested on
//! every platform; only Linux uses it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;

use crate::detect::{Vdf, steam_libraries, steam_root, vdf_pairs};
use crate::error::{Error, Result};

/// How a Steam game runs under Proton.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Compat {
    pub app_id: u32,
    /// The Steam client's folder.
    pub steam_root: PathBuf,
    /// The Steam library holding the game (the folder with `steamapps/`).
    pub library: PathBuf,
    /// `steamapps/compatdata/<appid>`: Proton's data for the game.
    pub compat_data: PathBuf,
    /// The Proton folder (with the `proton` script) Steam uses for the game.
    pub proton: Option<PathBuf>,
    /// The Steam Linux Runtime folder (with `_v2-entry-point`) that Proton
    /// asks for, when it asks for one.
    pub runtime: Option<PathBuf>,
}

/// Explicit choices that win over what is found (`instance.toml`).
#[derive(Debug, Clone, Default)]
pub struct Overrides {
    pub proton: Option<PathBuf>,
    pub prefix: Option<PathBuf>,
}

impl Compat {
    /// The Wine prefix (`compatdata/<appid>/pfx`).
    pub fn prefix(&self) -> PathBuf {
        self.compat_data.join("pfx")
    }

    /// `true` once Proton has created the prefix (the game ran once).
    pub fn prefix_ready(&self) -> bool {
        self.prefix().join("drive_c").is_dir()
    }

    /// The Windows user's profile inside the prefix
    /// (`drive_c/users/steamuser`).
    pub fn user_dir(&self) -> PathBuf {
        user_dir(&self.prefix())
    }

    /// The folder for a Windows known-folder variable inside the prefix.
    pub fn known_folder(&self, var: &str) -> Option<PathBuf> {
        known_folder(&self.prefix(), var)
    }

    /// `path` as a Windows program in this prefix sees it: the prefix's
    /// `C:` drive, and every other Linux path through `Z:`.
    pub fn guest_path(&self, path: &Path) -> String {
        guest_path(&self.prefix(), path)
    }

    /// The command that runs `exe` (a Linux path) under Proton the way Steam
    /// does, and waits until every Windows process in the prefix is gone.
    /// `install` is where the game is as the program sees it (the mounted
    /// view); `mounts` are folders the runtime container must also see.
    pub fn command(&self, exe: &Path, args: &[String], install: &Path, mounts: &[&Path]) -> Result<Command> {
        let proton = self.proton.as_ref().ok_or_else(|| {
            Error::invalid(format!(
                "no Proton found for Steam app {}: install one in Steam (Settings → Compatibility), \
                 run the game once from Steam, or set `proton` in the game's instance.toml",
                self.app_id
            ))
        })?;
        let script = proton.join("proton");
        let mut cmd = if let Some(rt) = &self.runtime {
            let mut c = Command::new(rt.join("_v2-entry-point"));
            c.arg("--verb=waitforexitandrun").arg("--").arg(&script);
            c
        } else {
            Command::new(&script)
        };
        cmd.arg("waitforexitandrun").arg(exe).args(args);
        let id = self.app_id.to_string();
        let libraries = steam_libraries();
        let join = |paths: &mut dyn Iterator<Item = PathBuf>| {
            paths.map(|p| p.display().to_string()).collect::<Vec<_>>().join(":")
        };
        let tool_paths = join(&mut [Some(proton.clone()), self.runtime.clone()].into_iter().flatten());
        let library_paths = join(&mut libraries.iter().map(|l| l.join("steamapps")));
        let extra = join(&mut mounts.iter().map(|p| p.to_path_buf()));
        cmd.env("STEAM_COMPAT_CLIENT_INSTALL_PATH", &self.steam_root)
            .env("STEAM_COMPAT_DATA_PATH", &self.compat_data)
            .env("STEAM_COMPAT_INSTALL_PATH", install)
            .env("STEAM_COMPAT_APP_ID", &id)
            .env("SteamAppId", &id)
            .env("SteamGameId", &id)
            .env("STEAM_COMPAT_TOOL_PATHS", tool_paths)
            .env("STEAM_COMPAT_LIBRARY_PATHS", library_paths);
        if !extra.is_empty() {
            cmd.env("STEAM_COMPAT_MOUNTS", extra);
        }
        Ok(cmd)
    }
}

/// `drive_c/users/steamuser` of a prefix.
pub fn user_dir(prefix: &Path) -> PathBuf {
    prefix.join("drive_c").join("users").join("steamuser")
}

/// A Windows known-folder variable (`%LOCALAPPDATA%`, `%MYGAMES%`, …) inside
/// the prefix. `None` for variables that aren't user folders.
pub fn known_folder(prefix: &Path, var: &str) -> Option<PathBuf> {
    let user = user_dir(prefix);
    Some(match var {
        "%LOCALAPPDATA%" => user.join("AppData").join("Local"),
        "%APPDATA%" => user.join("AppData").join("Roaming"),
        "%USERPROFILE%" => user,
        "%DOCUMENTS%" => user.join("Documents"),
        "%MYGAMES%" => user.join("Documents").join("My Games"),
        _ => return None,
    })
}

/// `path` as a Windows program in `prefix` sees it.
pub fn guest_path(prefix: &Path, path: &Path) -> String {
    let drive_c = prefix.join("drive_c");
    let (drive, rest) = match path.strip_prefix(&drive_c) {
        Ok(rest) => ("C:", rest),
        Err(_) => ("Z:", path.strip_prefix("/").unwrap_or(path)),
    };
    let rest = rest.to_string_lossy().replace('/', "\\");
    format!("{drive}\\{rest}")
}

/// `true` for programs that need Wine (`.exe`, `.bat`, `.com`, `.cmd`).
pub fn is_windows_program(exe: &Path) -> bool {
    exe.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["exe", "bat", "com", "cmd", "msi"].iter().any(|w| e.eq_ignore_ascii_case(w)))
}

/// What Loom runs Proton with for the game at `root`, from Steam's files.
/// `app_ids` are the plugin's Steam ids, tried first. Cached per game folder:
/// answers don't change while Loom runs, and paths are expanded often.
pub fn for_game(root: &Path, app_ids: &[u32], overrides: &Overrides) -> Option<Compat> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Option<Compat>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let key = root.to_path_buf();
    let cached = cache.lock().ok().and_then(|c| c.get(&key).cloned());
    let found = if let Some(found) = cached {
        found
    } else {
        let found = steam_root().and_then(|steam| find(&steam, root, app_ids));
        // Only a complete answer is kept: a Proton installed later (while
        // the MCP server runs) must still be found.
        if found.as_ref().is_some_and(|c| c.proton.is_some())
            && let Ok(mut c) = cache.lock()
        {
            c.insert(key, found.clone());
        }
        found
    };
    let mut compat = found?;
    if let Some(p) = &overrides.proton {
        compat.proton = Some(p.clone());
        compat.runtime = runtime_for(&compat.steam_root, p);
    }
    if let Some(prefix) = &overrides.prefix {
        // `prefix` names the `pfx` folder; compatdata is its parent.
        compat.compat_data = prefix.parent().map_or_else(|| prefix.clone(), Path::to_path_buf);
    }
    Some(compat)
}

/// [`for_game`] without the cache, against an explicit Steam folder.
pub fn find(steam: &Path, root: &Path, app_ids: &[u32]) -> Option<Compat> {
    // <library>/steamapps/common/<installdir>
    let common = root.parent()?;
    let steamapps = common.parent()?;
    if !common.file_name()?.eq_ignore_ascii_case("common") || !steamapps.file_name()?.eq_ignore_ascii_case("steamapps")
    {
        return None;
    }
    let library = steamapps.parent()?.to_path_buf();
    let installdir = root.file_name()?.to_string_lossy().into_owned();
    let installed_as = |id: u32| {
        std::fs::read_to_string(steamapps.join(format!("appmanifest_{id}.acf"))).is_ok_and(|acf| {
            vdf_pairs(&acf).iter().any(|(k, v)| k.eq_ignore_ascii_case("installdir") && *v == installdir)
        })
    };
    let app_id = app_ids.iter().copied().find(|id| installed_as(*id)).or_else(|| {
        std::fs::read_dir(steamapps).ok()?.flatten().find_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let id: u32 = name.strip_prefix("appmanifest_")?.strip_suffix(".acf")?.parse().ok()?;
            installed_as(id).then_some(id)
        })
    })?;
    let compat_data = steamapps.join("compatdata").join(app_id.to_string());
    let proton = proton_for(steam, app_id, &compat_data);
    let runtime = proton.as_deref().and_then(|p| runtime_for(steam, p));
    Some(Compat { app_id, steam_root: steam.to_path_buf(), library, compat_data, proton, runtime })
}

/// The Proton Steam uses for `app_id`: the tool chosen for the game in
/// Steam's settings, else the one that last ran its prefix, else the default
/// tool, else the newest installed Proton.
fn proton_for(steam: &Path, app_id: u32, compat_data: &Path) -> Option<PathBuf> {
    let tools = installed_tools(steam);
    let mapping = std::fs::read_to_string(steam.join("config").join("config.vdf")).ok().map(|t| Vdf::parse(&t));
    let mapped = |id: &str| {
        let name = mapping
            .as_ref()?
            .path(&["InstallConfigStore", "Software", "Valve", "Steam", "CompatToolMapping", id, "name"])?
            .as_str()?
            .to_owned();
        tools.iter().find(|(n, _)| n.eq_ignore_ascii_case(&name)).map(|(_, p)| p.clone())
    };
    mapped(&app_id.to_string()).or_else(|| last_used(compat_data)).or_else(|| mapped("0")).or_else(|| newest(&tools))
}

/// The Proton folder recorded in `compatdata/<appid>/config_info` by the
/// last run (its lines are paths inside the Proton folder, `…/files/…`).
fn last_used(compat_data: &Path) -> Option<PathBuf> {
    let info = std::fs::read_to_string(compat_data.join("config_info")).ok()?;
    info.lines().find_map(|l| {
        let (dir, _) = l.split_once("/files/")?;
        let dir = PathBuf::from(dir);
        dir.join("proton").is_file().then_some(dir)
    })
}

/// Every installed Proton, as `(internal name, folder)`: Valve's (in the
/// libraries' `steamapps/common`) and custom ones (`compatibilitytools.d`).
fn installed_tools(steam: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let mut libraries = steam_libraries();
    if !libraries.iter().any(|l| l == steam) {
        libraries.insert(0, steam.to_path_buf());
    }
    for lib in libraries {
        let Ok(rd) = std::fs::read_dir(lib.join("steamapps").join("common")) else { continue };
        for e in rd.flatten() {
            let dir = e.path();
            if dir.join("proton").is_file() {
                out.push((valve_tool_name(&e.file_name().to_string_lossy()), dir));
            }
        }
    }
    let custom_roots = [steam.join("compatibilitytools.d"), PathBuf::from("/usr/share/steam/compatibilitytools.d")];
    for root in custom_roots {
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for e in rd.flatten() {
            let dir = e.path();
            let Ok(text) = std::fs::read_to_string(dir.join("compatibilitytool.vdf")) else { continue };
            let vdf = Vdf::parse(&text);
            for (name, tool) in vdf.path(&["compatibilitytools", "compat_tools"]).map_or(&[][..], Vdf::entries) {
                let install = tool.get("install_path").and_then(Vdf::as_str).unwrap_or(".");
                let folder = dir.join(install);
                if folder.join("proton").is_file() {
                    out.push((name.clone(), std::fs::canonicalize(&folder).unwrap_or(folder)));
                }
            }
        }
    }
    out
}

/// Steam's internal name for one of Valve's Proton folders:
/// `Proton - Experimental` → `proton_experimental`, `Proton 9.0 (Beta)` →
/// `proton_9`, `Proton 6.3` → `proton_63`, `Proton Hotfix` → `proton_hotfix`.
fn valve_tool_name(folder: &str) -> String {
    let lower = folder.to_ascii_lowercase();
    if lower.contains("experimental") {
        return "proton_experimental".into();
    }
    if lower.contains("hotfix") {
        return "proton_hotfix".into();
    }
    let version: String =
        lower.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| *c == '.' || c.is_ascii_digit()).collect();
    match version.split_once('.') {
        Some((major, "0")) => format!("proton_{major}"),
        Some((major, minor)) => format!("proton_{major}{minor}"),
        None if !version.is_empty() => format!("proton_{version}"),
        None => lower.replace(' ', "_"),
    }
}

/// Experimental first (what Steam picks for verified games), then the
/// highest version.
fn newest(tools: &[(String, PathBuf)]) -> Option<PathBuf> {
    let rank = |name: &str| -> (u8, u32) {
        if name == "proton_experimental" {
            return (2, 0);
        }
        let digits: String = name.chars().filter(char::is_ascii_digit).collect();
        (1, digits.parse().unwrap_or(0))
    };
    tools.iter().max_by_key(|(n, _)| rank(n)).map(|(_, p)| p.clone())
}

/// The Steam Linux Runtime a Proton folder asks for (`require_tool_appid`
/// in its `toolmanifest.vdf`), when it is installed.
fn runtime_for(steam: &Path, proton: &Path) -> Option<PathBuf> {
    let manifest = Vdf::parse(&std::fs::read_to_string(proton.join("toolmanifest.vdf")).ok()?);
    let id: u32 = manifest.path(&["manifest", "require_tool_appid"])?.as_str()?.parse().ok()?;
    let mut libraries = steam_libraries();
    if !libraries.iter().any(|l| l == steam) {
        libraries.insert(0, steam.to_path_buf());
    }
    libraries
        .iter()
        .filter_map(|lib| crate::detect::steam_app_dir(lib, id))
        .find(|dir| dir.join("_v2-entry-point").is_file())
}

/// Whether the Steam client is running (Proton games need it for their
/// Steam API calls). Reads `~/.steam/steam.pid`.
pub fn steam_running() -> bool {
    let Some(home) = dirs::home_dir() else { return false };
    let Ok(pid) = std::fs::read_to_string(home.join(".steam").join("steam.pid")) else { return false };
    let pid = pid.trim();
    !pid.is_empty() && Path::new("/proc").join(pid).join("exe").exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake Steam folder with one library holding a game and a Proton.
    fn steam(t: &Path, with_mapping: bool) -> (PathBuf, PathBuf) {
        let steam = t.join("Steam");
        let apps = steam.join("steamapps");
        let game = apps.join("common").join("Skyrim Special Edition");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(
            apps.join("appmanifest_489830.acf"),
            "\"AppState\" { \"appid\" \"489830\" \"installdir\" \"Skyrim Special Edition\" }",
        )
        .unwrap();
        for (dir, require) in [("Proton - Experimental", true), ("Proton 9.0 (Beta)", false)] {
            let p = apps.join("common").join(dir);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("proton"), "#!/bin/sh\n").unwrap();
            if require {
                std::fs::write(
                    p.join("toolmanifest.vdf"),
                    "\"manifest\" { \"commandline\" \"/proton %verb%\" \"require_tool_appid\" \"4183110\" }",
                )
                .unwrap();
            }
        }
        let rt = apps.join("common").join("SteamLinuxRuntime_4");
        std::fs::create_dir_all(&rt).unwrap();
        std::fs::write(rt.join("_v2-entry-point"), "").unwrap();
        std::fs::write(
            apps.join("appmanifest_4183110.acf"),
            "\"AppState\" { \"appid\" \"4183110\" \"installdir\" \"SteamLinuxRuntime_4\" }",
        )
        .unwrap();
        std::fs::create_dir_all(steam.join("config")).unwrap();
        if with_mapping {
            std::fs::write(
                steam.join("config").join("config.vdf"),
                r#""InstallConfigStore" { "Software" { "Valve" { "Steam" { "CompatToolMapping" {
                    "489830" { "name" "proton_9" } } } } } }"#,
            )
            .unwrap();
        }
        (steam, game)
    }

    #[test]
    fn a_steam_game_has_a_prefix_and_a_proton() {
        let t = tempfile::tempdir().unwrap();
        let (steam, game) = steam(t.path(), false);
        let c = find(&steam, &game, &[489_830]).unwrap();
        assert_eq!(c.app_id, 489_830);
        assert_eq!(c.compat_data, steam.join("steamapps/compatdata/489830"));
        assert!(c.proton.as_ref().unwrap().ends_with("Proton - Experimental"), "{c:?}");
        assert!(c.runtime.as_ref().unwrap().ends_with("SteamLinuxRuntime_4"), "{c:?}");
        // Without the plugin's ids, the manifests still name the game.
        assert_eq!(find(&steam, &game, &[]).unwrap().app_id, 489_830);
        // Not in a Steam library: not a Proton game.
        assert!(find(&steam, t.path(), &[489_830]).is_none());
    }

    #[test]
    fn the_tool_chosen_in_steam_wins() {
        let t = tempfile::tempdir().unwrap();
        let (steam, game) = steam(t.path(), true);
        let c = find(&steam, &game, &[489_830]).unwrap();
        assert!(c.proton.as_ref().unwrap().ends_with("Proton 9.0 (Beta)"), "{c:?}");
        assert_eq!(c.runtime, None, "that Proton asks for no runtime");
    }

    #[test]
    fn the_last_proton_that_ran_the_prefix_is_next() {
        let t = tempfile::tempdir().unwrap();
        let (steam, game) = steam(t.path(), false);
        let data = steam.join("steamapps/compatdata/489830");
        std::fs::create_dir_all(&data).unwrap();
        let p9 = steam.join("steamapps/common/Proton 9.0 (Beta)");
        std::fs::write(data.join("config_info"), format!("9.0-1\n{}/files/share/fonts/\n", p9.display())).unwrap();
        assert_eq!(find(&steam, &game, &[489_830]).unwrap().proton, Some(p9));
    }

    #[test]
    fn valve_names() {
        assert_eq!(valve_tool_name("Proton - Experimental"), "proton_experimental");
        assert_eq!(valve_tool_name("Proton 9.0 (Beta)"), "proton_9");
        assert_eq!(valve_tool_name("Proton 10.0"), "proton_10");
        assert_eq!(valve_tool_name("Proton 6.3"), "proton_63");
        assert_eq!(valve_tool_name("Proton Hotfix"), "proton_hotfix");
    }

    #[test]
    fn paths_as_wine_sees_them() {
        let pfx = Path::new("/home/me/.steam/steamapps/compatdata/1/pfx");
        assert_eq!(
            guest_path(pfx, &pfx.join("drive_c/users/steamuser/AppData/Local/Skyrim Special Edition/Plugins.txt")),
            r"C:\users\steamuser\AppData\Local\Skyrim Special Edition\Plugins.txt"
        );
        assert_eq!(guest_path(pfx, Path::new("/home/me/Loom/view")), r"Z:\home\me\Loom\view");
        assert_eq!(known_folder(pfx, "%MYGAMES%").unwrap(), pfx.join("drive_c/users/steamuser/Documents/My Games"));
        assert!(known_folder(pfx, "{game}").is_none());
        assert!(is_windows_program(Path::new("/x/SSEEdit.EXE")));
        assert!(!is_windows_program(Path::new("/usr/bin/loot")));
    }
}
