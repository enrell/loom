//! `loom doctor`: everything wrong with a game setup, each problem with a
//! machine-readable code and — when there is one — the exact command that
//! fixes it. This is what an agent reads to repair a setup.

use std::collections::HashSet;

use serde::Serialize;

use crate::library::Game;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, Serialize)]
pub struct Problem {
    pub severity: Severity,
    /// Stable identifier (`missing-master`, `master-order`, …).
    pub code: &'static str,
    pub message: String,
    /// What it is about (a mod, a plugin file, a path).
    pub subject: String,
    /// A `loom` command that fixes it, when one exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

fn p(
    severity: Severity,
    code: &'static str,
    subject: impl Into<String>,
    message: impl Into<String>,
    fix: Option<String>,
) -> Problem {
    Problem { severity, code, message: message.into(), subject: subject.into(), fix }
}

/// The folders on the way to `path` that have a sibling with the same name in
/// another case (`share/Loom` next to `share/loom`), as `(folder, sibling)`.
fn case_twins(path: &std::path::Path) -> Vec<(std::path::PathBuf, std::path::PathBuf)> {
    let mut out = Vec::new();
    for dir in path.ancestors() {
        let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else { continue };
        let Ok(entries) = std::fs::read_dir(parent) else { continue };
        let name = name.to_string_lossy();
        for e in entries.flatten() {
            let other = e.file_name().to_string_lossy().into_owned();
            if other != name && other.to_lowercase() == name.to_lowercase() {
                out.push((dir.to_path_buf(), e.path()));
            }
        }
    }
    out.reverse();
    out
}

impl Game {
    /// Linux: can this Windows game run under Proton from Loom?
    fn check_proton(&self, out: &mut Vec<Problem>) {
        let Some(exe) = self.spec().executables.iter().find(|e| e.default) else { return };
        if !crate::proton::is_windows_program(std::path::Path::new(&exe.path)) {
            return;
        }
        let Some(compat) = self.compat() else {
            out.push(p(
                Severity::Error,
                "no-proton-prefix",
                self.root().display().to_string(),
                "this is a Windows game, and it isn't in a Steam library, so Loom can't find its Proton prefix",
                Some(format!("set `prefix` and `proton` in {}", self.library_dir().join("instance.toml").display())),
            ));
            return;
        };
        if compat.proton.is_none() {
            out.push(p(
                Severity::Error,
                "no-proton",
                format!("Steam app {}", compat.app_id),
                "no Proton is installed for this game",
                Some("pick one in Steam: the game's Properties → Compatibility".into()),
            ));
        }
        if !compat.prefix_ready() {
            out.push(p(
                Severity::Warning,
                "proton-prefix-missing",
                compat.prefix().display().to_string(),
                "the game's Proton prefix doesn't exist yet; the load order and logs live there",
                Some("start the game once from Steam, then quit".into()),
            ));
        }
    }

    /// Runs every check. Errors first.
    pub fn doctor(&self) -> Vec<Problem> {
        let mut out = Vec::new();
        let id = self.id().to_owned();
        let spec = self.spec();

        if !crate::detect::is_install(spec, self.root()) {
            out.push(p(
                Severity::Error,
                "game-missing",
                self.root().display().to_string(),
                format!("{} is not at {} anymore", spec.name, self.root().display()),
                Some(format!("loom game set-path {id} <folder>")),
            ));
        }
        if let Ok(changed) = self.loom.plugins.verify()
            && changed.contains(&self.plugin.lock.id)
        {
            out.push(p(
                Severity::Warning,
                "plugin-modified",
                &self.plugin.lock.id,
                "the game plugin's files changed since it was installed",
                Some(format!("loom plugin add {}", self.plugin.lock.source.trim_start_matches("path:"))),
            ));
        }
        if crate::library::native_linux() {
            if !crate::launch::mount_available() {
                out.push(p(
                    Severity::Error,
                    "no-vfs",
                    "openvfs",
                    "games can't be started: FUSE is not available (no /dev/fuse or fusermount3)",
                    Some("sudo pacman -S fuse3   # or your distribution's fuse3 package".into()),
                ));
            }
            self.check_proton(&mut out);
            for (path, twin) in case_twins(&self.mountpoint()) {
                out.push(p(
                    Severity::Error,
                    "case-twin",
                    path.display().to_string(),
                    format!(
                        "{} and {} differ only in case: Windows programs (the game under Proton) see them as one \
                         folder, and one that lowercases its paths opens the wrong one (Community Shaders then \
                         fails to compile every shader)",
                        path.display(),
                        twin.display()
                    ),
                    Some(format!("rename or remove {}", twin.display())),
                ));
            }
        } else {
            let vfs_ok = crate::launch::mount_available()
                || crate::launch::openvfs_binaries(self.loom.config.openvfs_dir.as_deref()).is_ok();
            if !vfs_ok {
                out.push(p(
                    Severity::Error,
                    "no-vfs",
                    "openvfs",
                    "games can't be started: neither WinFsp nor the openvfs hook binaries are available",
                    Some("winget install WinFsp.WinFsp".into()),
                ));
            }
        }

        match self.profile() {
            Err(e) => out.push(p(Severity::Error, "profile-broken", self.active_profile(), e.to_string(), None)),
            Ok(profile) => {
                for m in &profile.mods {
                    let dir = self.mods_dir().join(&m.name);
                    if !dir.is_dir() {
                        out.push(p(
                            Severity::Error,
                            "mod-missing",
                            &m.name,
                            format!("mod {:?} is in the profile but its folder is gone", m.name),
                            Some(format!("loom mod remove {id} \"{}\"", m.name)),
                        ));
                    } else if m.enabled && !crate::fsx::has_files(&dir) {
                        out.push(p(
                            Severity::Warning,
                            "mod-empty",
                            &m.name,
                            format!("mod {:?} has no files", m.name),
                            None,
                        ));
                    }
                }
            }
        }

        if self.has_load_order() {
            self.check_load_order(&id, &mut out);
        }

        let ow = crate::fsx::walk_files(&self.overwrite_dir()).map_or(0, |f| f.len());
        if ow > 0 {
            out.push(p(
                Severity::Info,
                "overwrite-not-empty",
                "overwrite",
                format!("{ow} file(s) written by the game or tools are in the overwrite folder"),
                Some(format!("loom overwrite to-mod {id} \"<new mod name>\"")),
            ));
        }
        let providers = self.file_providers().unwrap_or_default();
        self.check_native_plugins(&id, &providers, &mut out);
        self.check_shader_features(&id, &providers, &mut out);
        let conflicts = crate::mods::conflicts_in(providers);
        if !conflicts.is_empty() {
            out.push(p(
                Severity::Info,
                "file-conflicts",
                "mods",
                format!("{} file(s) are provided by more than one enabled mod; the higher mod wins", conflicts.len()),
                Some(format!("loom mod conflicts {id}")),
            ));
        }
        out.sort_by_key(|x| x.severity);
        out
    }

    /// Native plugin DLLs (script extender plugins) against the game's
    /// version, the extender's version, and each other. These are what make a
    /// game start in minutes and then show an error window, so they are
    /// checked here, from the files, without starting anything.
    fn check_native_plugins(
        &self,
        id: &str,
        providers: &std::collections::BTreeMap<String, (String, Vec<String>)>,
        out: &mut Vec<Problem>,
    ) {
        let Some(native) = &self.spec().native_plugins else { return };
        let dir = format!("{}/", crate::paths::fold(&native.dir).trim_matches('/'));
        let is_binary = |rel: &str| {
            std::path::Path::new(rel)
                .extension()
                .is_some_and(|e| ["dll", "exe", "asi"].iter().any(|x| e.eq_ignore_ascii_case(x)))
        };

        // Two mods with the same DLL at different versions: one silently wins.
        for (path, mods) in providers.values().filter(|(path, mods)| mods.len() > 1 && is_binary(path)) {
            let file = |m: &str| crate::paths::join_rel(&self.mods_dir().join(m), path);
            let winner = &mods[0];
            for loser in &mods[1..] {
                if files_differ(&file(winner), &file(loser)) {
                    out.push(p(
                        Severity::Warning,
                        "dll-conflict",
                        path,
                        format!(
                            "{path} is in {winner:?} (used) and {loser:?} (ignored) with different contents; \
                             the game loads only one, and the other mod may need its own version"
                        ),
                        Some(format!("loom mod conflicts {id}")),
                    ));
                }
            }
        }

        let plugins: Vec<(&String, &Vec<String>)> = providers
            .iter()
            .filter(|(key, (path, _))| key.starts_with(&dir) && path.to_ascii_lowercase().ends_with(".dll"))
            .map(|(_, (path, mods))| (path, mods))
            .collect();
        if plugins.is_empty() {
            return;
        }
        if let Some(loader) = &native.loader
            && self.provider_of(loader).is_none()
        {
            out.push(p(
                Severity::Warning,
                "native-loader-missing",
                loader,
                format!(
                    "{} plugin(s) in {} need {loader}, which no mod or the game folder provides; they will not load",
                    plugins.len(),
                    native.dir
                ),
                None,
            ));
        }
        let runtime = self.runtime();
        let Some(game_version) = runtime.version else { return };
        let installed = native.loader.as_deref().and_then(|l| self.extender_version(l, game_version));
        for (path, mods) in plugins {
            let file = crate::paths::join_rel(&self.mods_dir().join(&mods[0]), path);
            let Ok(plugin) = crate::pe::skse_plugin(&file) else { continue };
            let Some(why) = crate::pe::skse_incompatibility(&plugin, game_version, installed) else { continue };
            let meta = self.mod_meta(&mods[0]).unwrap_or_default();
            let fix = match meta.nexus {
                // A FOMOD mod keeps one build per game version in one archive;
                // the others ship a file per build.
                Some(n) => format!(
                    "loom mod fomod {id} --mod \"{0}\" shows its build options (then loom mod reinstall {id} \"{0}\" \
                     --choice \"<the build for {1}>\"); if it has none, loom nexus files {id} {2} and install the file marked fits",
                    mods[0],
                    runtime.describe(),
                    n.mod_id
                ),
                None if meta.source.is_some() => format!(
                    "loom mod fomod {id} --mod \"{0}\" shows its build options (then loom mod reinstall {id} \"{0}\" \
                     --choice \"<the build for {1}>\"); otherwise replace {path} with that build",
                    mods[0],
                    runtime.describe()
                ),
                None => format!("replace {path} in {:?} with the build for {}", mods[0], runtime.describe()),
            };
            out.push(p(
                Severity::Error,
                "native-plugin-incompatible",
                path,
                format!("{path} from {:?} will not load on this game ({}): {why}", mods[0], runtime.describe()),
                Some(fix),
            ));
        }
    }

    /// Community Shaders add-ons that overwrite the same feature of a newer
    /// install: the old `Shaders/Features/<name>.ini` (and the shader files
    /// beside it) win over the core's, so the feature runs on stale shaders
    /// and the game recompiles its shader cache for nothing.
    fn check_shader_features(
        &self,
        id: &str,
        providers: &std::collections::BTreeMap<String, (String, Vec<String>)>,
        out: &mut Vec<Problem>,
    ) {
        for (path, mods) in providers.values().filter(|(path, mods)| {
            mods.len() > 1
                && path.to_ascii_lowercase().contains("shaders/features/")
                && std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("ini"))
        }) {
            let version = |m: &str| feature_version(&crate::paths::join_rel(&self.mods_dir().join(m), path));
            let Some(winner) = version(&mods[0]) else { continue };
            let Some((newer, newer_version)) =
                mods[1..].iter().find_map(|m| version(m).filter(|v| *v > winner).map(|v| (m, v)))
            else {
                continue;
            };
            out.push(p(
                Severity::Warning,
                "stale-shader-feature",
                path,
                format!(
                    "{path} is version {} in {:?} (used) but {} in {newer:?} (ignored): the older add-on \
                     overrides the newer one's shaders. Disable {:?} if {newer:?} already includes this feature",
                    fmt_version(&winner),
                    mods[0],
                    fmt_version(&newer_version),
                    mods[0],
                ),
                Some(format!("loom mod disable {id} \"{}\"", mods[0])),
            ));
        }
    }

    /// The script extender's packed version. The loader (`skse64_loader.exe`)
    /// carries no useful version; the extender's own DLL for this game version
    /// (`skse64_1_6_1179.dll`) does. `None` when neither says.
    fn extender_version(&self, loader: &str, game: crate::runtime::Version) -> Option<u32> {
        let own_dll = loader
            .strip_suffix("loader.exe")
            .map(|prefix| format!("{prefix}{}_{}_{}.dll", game.major, game.minor, game.build));
        own_dll.into_iter().chain([loader.to_owned()]).find_map(|rel| {
            let version = crate::pe::file_version(&self.provider_of(&rel)?)?;
            Some(crate::pe::packed_skse_version(version)).filter(|packed| *packed != 0)
        })
    }

    fn check_load_order(&self, id: &str, out: &mut Vec<Problem>) {
        let Ok(order) = self.load_order() else { return };
        let spec = self.spec().load_order.as_ref().expect("checked");
        let position: std::collections::HashMap<String, usize> =
            order.iter().enumerate().map(|(i, e)| (e.name.to_lowercase(), i)).collect();
        let mut reported_order = HashSet::new();
        for (i, e) in order.iter().enumerate().filter(|(_, e)| e.active) {
            for m in &e.masters {
                match position.get(&m.to_lowercase()) {
                    None => out.push(p(
                        Severity::Error,
                        "missing-master",
                        &e.name,
                        format!("{} needs {m}, which no enabled mod or the game provides", e.name),
                        Some(format!("loom order disable {id} \"{}\"", e.name)),
                    )),
                    Some(&j) if !order[j].active => out.push(p(
                        Severity::Error,
                        "inactive-master",
                        &e.name,
                        format!("{} needs {m}, which is disabled", e.name),
                        Some(format!("loom order enable {id} \"{m}\"")),
                    )),
                    Some(&j) if j > i && reported_order.insert(e.name.clone()) => out.push(p(
                        Severity::Error,
                        "master-order",
                        &e.name,
                        format!("{} loads before its master {m}", e.name),
                        Some(format!("loom order sort {id}")),
                    )),
                    _ => {}
                }
            }
        }
        let full = order.iter().filter(|e| e.active && !e.is_light).count();
        if full > spec.max_plugins as usize {
            out.push(p(
                Severity::Error,
                "too-many-plugins",
                "load order",
                format!("{full} full plugins are active; the game loads at most {}", spec.max_plugins),
                None,
            ));
        }
    }
}

/// `Version = 2-0-3` of a Community Shaders feature `.ini`, as numbers.
fn feature_version(file: &std::path::Path) -> Option<Vec<u32>> {
    let text = std::fs::read_to_string(file).ok()?;
    let line = text.lines().find_map(|l| l.trim().strip_prefix("Version"))?;
    line.trim_start().strip_prefix('=')?.trim().split('-').map(|n| n.trim().parse().ok()).collect()
}

fn fmt_version(v: &[u32]) -> String {
    v.iter().map(u32::to_string).collect::<Vec<_>>().join(".")
}

/// Whether two files differ (by size, then by content).
fn files_differ(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) if x.len() != y.len() => true,
        (Ok(_), Ok(_)) => std::fs::read(a).ok() != std::fs::read(b).ok(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::InstallOptions;
    use crate::pe::SKSE_ADDRESS_LIBRARY;
    use crate::pe::fixtures::{V_1170, V_1179, fake_pe, skse_data};
    use crate::testutil::{World, world};

    fn install(w: &World, name: &str, files: &[(&str, &[u8])]) {
        let src = w.folder(name, files);
        w.game
            .install_mod(&src, &InstallOptions { name: Some(name.into()), replace: true, ..InstallOptions::default() })
            .unwrap();
    }

    fn plugin(independence: u32, compatible: &[u32]) -> Vec<u8> {
        fake_pe(None, Some(&skse_data(independence, compatible)))
    }

    fn problems(w: &World, code: &str) -> Vec<Problem> {
        w.game.doctor().into_iter().filter(|p| p.code == code).collect()
    }

    /// The extender itself: `skse64_loader.exe` with file version 0.2.2.`beta`.
    fn loader(beta: u32) -> Vec<u8> {
        fake_pe(Some((0x0000_0002, 0x0002_0000 | beta)), None)
    }

    #[test]
    fn a_plugin_built_for_another_game_version_is_an_error() {
        let w = world();
        install(&w, "Loader", &[("skse64_loader.exe", &loader(6))]);
        install(&w, "Old", &[("SKSE/Plugins/old.dll", &plugin(0, &[V_1170]))]);
        install(&w, "Fine", &[("SKSE/Plugins/fine.dll", &plugin(0, &[V_1179]))]);
        install(&w, "AddressLib", &[("SKSE/Plugins/al.dll", &plugin(SKSE_ADDRESS_LIBRARY, &[]))]);
        let bad = problems(&w, "native-plugin-incompatible");
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert_eq!(bad[0].severity, Severity::Error);
        assert!(bad[0].subject.ends_with("old.dll"), "{}", bad[0].subject);
        assert!(bad[0].message.contains("1.6.1170") && bad[0].message.contains("1.6.1179"), "{}", bad[0].message);
        assert!(bad[0].message.contains("\"Old\""), "names the mod to fix: {}", bad[0].message);
    }

    #[test]
    fn an_old_extender_is_reported_with_both_versions() {
        let w = world();
        install(&w, "Loader", &[("skse64_loader.exe", &loader(4))]);
        let mut data = skse_data(SKSE_ADDRESS_LIBRARY, &[]);
        data[844..848].copy_from_slice(&0x0202_0050u32.to_le_bytes()); // needs 2.2.5
        install(&w, "NeedsNew", &[("SKSE/Plugins/new.dll", &fake_pe(None, Some(&data)))]);
        let bad = problems(&w, "native-plugin-incompatible");
        assert_eq!(bad.len(), 1);
        assert!(bad[0].message.contains("2.2.5") && bad[0].message.contains("2.2.4"), "{}", bad[0].message);
        // Updating the extender clears it.
        install(&w, "Loader", &[("skse64_loader.exe", &loader(6))]);
        assert!(problems(&w, "native-plugin-incompatible").is_empty());
    }

    #[test]
    fn plugins_without_their_loader_are_flagged() {
        let w = world();
        install(&w, "Fine", &[("SKSE/Plugins/fine.dll", &plugin(SKSE_ADDRESS_LIBRARY, &[]))]);
        assert_eq!(problems(&w, "native-loader-missing").len(), 1);
        install(&w, "Loader", &[("skse64_loader.exe", &loader(6))]);
        assert!(problems(&w, "native-loader-missing").is_empty());
    }

    #[test]
    fn a_dll_two_mods_disagree_on_is_a_warning_only_when_they_differ() {
        let w = world();
        install(&w, "A", &[("SKSE/Plugins/shared.dll", b"version one")]);
        install(&w, "B", &[("SKSE/Plugins/shared.dll", b"version one")]);
        assert!(problems(&w, "dll-conflict").is_empty(), "identical files are harmless");
        install(&w, "C", &[("SKSE/Plugins/shared.dll", b"version two!")]);
        let c = problems(&w, "dll-conflict");
        assert_eq!(c.len(), 2, "{c:?}");
        assert!(c.iter().all(|p| p.severity == Severity::Warning && p.message.contains("\"C\" (used)")));
        // A texture two mods provide is an ordinary conflict, not this.
        install(&w, "T1", &[("textures/a.dds", b"1")]);
        install(&w, "T2", &[("textures/a.dds", b"2")]);
        assert_eq!(problems(&w, "dll-conflict").len(), 2);
        assert_eq!(problems(&w, "file-conflicts").len(), 1);
    }

    #[test]
    fn an_old_shader_feature_over_a_newer_one_is_flagged() {
        let w = world();
        install(&w, "Core", &[("Data/Shaders/Features/GrassLighting.ini", b"[Info]\nVersion = 2-0-3\n")]);
        install(&w, "Addon", &[("Data/Shaders/Features/GrassLighting.ini", b"[Info]\nVersion = 2-0-0\n")]);
        let c = problems(&w, "stale-shader-feature");
        assert_eq!(c.len(), 1, "{c:?}");
        assert!(c[0].message.contains("2.0.0") && c[0].message.contains("2.0.3"), "{}", c[0].message);
        assert!(c[0].fix.as_deref().is_some_and(|f| f.contains("\"Addon\"")), "{:?}", c[0].fix);
        // The newer one on top is fine.
        install(&w, "Newer", &[("Data/Shaders/Features/GrassLighting.ini", b"[Info]\nVersion = 2-1-0\n")]);
        assert!(problems(&w, "stale-shader-feature").is_empty());
    }

    #[test]
    fn an_unknown_game_version_does_not_invent_errors() {
        let w = crate::testutil::world_at(None);
        install(&w, "Loader", &[("skse64_loader.exe", &loader(6))]);
        install(&w, "Old", &[("SKSE/Plugins/old.dll", &plugin(0, &[V_1170]))]);
        assert!(problems(&w, "native-plugin-incompatible").is_empty());
    }

    fn needs_new_extender() -> Vec<u8> {
        let mut data = skse_data(SKSE_ADDRESS_LIBRARY, &[]);
        data[844..848].copy_from_slice(&0x0202_0050u32.to_le_bytes()); // needs 2.2.5
        fake_pe(None, Some(&data))
    }

    #[test]
    fn the_extenders_version_comes_from_its_dll_for_this_game_version() {
        let w = world();
        // The loader carries no version; the runtime's own DLL is 0.2.2.4.
        install(&w, "SKSE", &[("skse64_loader.exe", &fake_pe(None, None)), ("skse64_1_6_1179.dll", &loader(4))]);
        install(&w, "NeedsNew", &[("SKSE/Plugins/new.dll", &needs_new_extender())]);
        let bad = problems(&w, "native-plugin-incompatible");
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert!(bad[0].message.contains("2.2.5") && bad[0].message.contains("2.2.4"), "{}", bad[0].message);
        // The DLL of another game version says nothing about this one, and an
        // unknown extender version is not an error.
        let w = world();
        install(&w, "SKSE", &[("skse64_loader.exe", &fake_pe(None, None)), ("skse64_1_5_97.dll", &loader(9))]);
        install(&w, "NeedsNew", &[("SKSE/Plugins/new.dll", &needs_new_extender())]);
        assert!(problems(&w, "native-plugin-incompatible").is_empty());
    }

    // Needs a case-sensitive filesystem to create the twin folders at all.
    #[cfg(target_os = "linux")]
    #[test]
    fn folders_that_differ_only_in_case_are_found() {
        let t = tempfile::tempdir().unwrap();
        let view = t.path().join("share").join("Loom").join("games").join("x").join("view");
        std::fs::create_dir_all(&view).unwrap();
        assert_eq!(super::case_twins(&view), Vec::new());
        std::fs::create_dir_all(t.path().join("share").join("loom")).unwrap();
        let twins = super::case_twins(&view);
        assert_eq!(twins.len(), 1, "{twins:?}");
        assert!(twins[0].0.ends_with("share/Loom") && twins[0].1.ends_with("share/loom"));
    }

    #[test]
    fn a_mod_can_provide_the_game_executable() {
        use crate::runtime::Version;
        let w = world();
        std::fs::write(w.game.root().join("SkyrimSE.exe"), fake_pe(Some(((1 << 16) | 6, 1179 << 16)), None)).unwrap();
        assert_eq!(w.game.runtime().version, Some(Version::new(1, 6, 1179)));
        // A downgrade kept out of the game folder: the view runs this build.
        install(
            &w,
            "Downgrade",
            &[("SkyrimSE.exe", &fake_pe(Some(((1 << 16) | 6, 1170 << 16)), None)), ("skse64_loader.exe", b"x")],
        );
        assert_eq!(w.game.runtime().version, Some(Version::new(1, 6, 1170)));
    }
}
