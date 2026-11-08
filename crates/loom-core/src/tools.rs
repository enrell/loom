//! Companion tools (translators, xEdit-style editors, patchers) run inside
//! the profile's virtual view, writing into a **generated mod**.
//!
//! A tool sees exactly the modded game, without anything being deployed;
//! whatever it writes becomes `Generated - <tool>`, an ordinary mod that can
//! be reordered, disabled or deleted. `{game}` in a tool's arguments is the
//! game folder *as the tool sees it* (the mount point, or the hooked folder).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use loom_plugin::{ToolOutput, ToolSpec};
use serde::Serialize;

use crate::error::{Context, Error, Result};
use crate::launch::{Mode, Target};
use crate::library::Game;
use crate::mods::{ModMeta, now};

#[derive(Debug, Clone, Serialize)]
pub struct ToolInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub homepage: Option<String>,
    /// Where the executable was found, if it was.
    pub found: Option<PathBuf>,
    pub output: ToolOutput,
    /// Also offered next to the game's executables.
    pub launcher: bool,
    pub agent_notes: String,
    /// The plugin that declares it.
    pub plugin: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolReport {
    pub tool: String,
    pub run: crate::launch::LaunchReport,
    /// The mod that received the tool's output (generated-mod tools).
    pub output_mod: Option<String>,
}

impl Game {
    /// Tools for this game: its own plugin's plus any `tools` plugin's.
    pub fn tools(&self) -> Result<Vec<ToolInfo>> {
        let specs = self.plugin_tools()?;
        // One walk of each folder answers every tool, instead of one walk per tool.
        let mut index = ExeIndex::new(specs.iter().flat_map(|(_, t)| &t.exe));
        Ok(specs
            .into_iter()
            .map(|(plugin, t)| ToolInfo {
                found: self.tool_roots(&t).iter().find_map(|r| index.find(r, &t.exe)),
                id: t.id,
                name: t.name,
                description: t.description,
                homepage: t.homepage,
                output: t.output,
                launcher: t.launcher,
                agent_notes: t.agent_notes,
                plugin,
            })
            .collect())
    }

    /// Expands a user folder (`%MYGAMES%`, `%LOCALAPPDATA%`, …) inside a tool
    /// argument (`-I:%MYGAMES%/Skyrim Special Edition/Skyrim.ini`). The
    /// folder after it follows the installed store, as `Plugins.txt` does.
    fn expand_user_paths(&self, arg: &str) -> String {
        const VARS: [&str; 5] = ["%LOCALAPPDATA%", "%APPDATA%", "%USERPROFILE%", "%DOCUMENTS%", "%MYGAMES%"];
        let Some(at) = VARS.iter().filter_map(|v| arg.find(v)).min() else {
            return arg.to_owned();
        };
        let template = crate::loadorder::apply_store_folder(self.id(), &arg[at..], self.runtime().store);
        match self.expand_path(&template) {
            Ok(path) => format!("{}{}", &arg[..at], self.guest_path(&path)),
            Err(_) => arg.to_owned(),
        }
    }

    /// The tool declarations that apply to this game.
    pub(crate) fn tool_specs(&self) -> Result<Vec<ToolSpec>> {
        Ok(self.plugin_tools()?.into_iter().map(|(_, t)| t).collect())
    }

    /// Each tool that applies to this game, with the id of its plugin.
    fn plugin_tools(&self) -> Result<Vec<(String, ToolSpec)>> {
        let mut specs = Vec::new();
        for p in self.loom.plugins.list()? {
            let own = p.lock.id == self.plugin.lock.id;
            for t in &p.manifest.tools {
                let applies = if t.games.is_empty() {
                    own || p.manifest.game.is_none()
                } else {
                    t.games.iter().any(|g| g == self.id())
                };
                if applies {
                    specs.push((p.lock.id.clone(), t.clone()));
                }
            }
        }
        Ok(specs)
    }

    pub(crate) fn tool_spec(&self, id: &str) -> Result<ToolSpec> {
        for p in self.loom.plugins.list()? {
            if let Some(t) = p.manifest.tools.iter().find(|t| t.id == id) {
                return Ok(t.clone());
            }
        }
        Err(Error::invalid(format!("no installed plugin declares a tool {id:?}")))
    }

    /// Looks for the tool in the configured tool folders, the folders where
    /// Loom installs programs ([`crate::library::Loom::programs_dir`]), the plugin's search folders, the game folder and the
    /// enabled mods.
    pub fn find_tool_exe(&self, t: &ToolSpec) -> Option<PathBuf> {
        let mut index = ExeIndex::new(&t.exe);
        self.tool_roots(t).iter().find_map(|r| index.find(r, &t.exe))
    }

    /// The folders searched for a tool, in order.
    fn tool_roots(&self, t: &ToolSpec) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = self.loom.config.tool_paths.clone();
        // Where `outside_game` tools are installed.
        for own in [self.loom.programs_dir(), self.loom.home().join("tools")] {
            if !roots.contains(&own) {
                roots.push(own);
            }
        }
        roots.extend(t.search.iter().filter_map(|s| self.expand_path(s).ok()));
        roots.push(self.root().to_path_buf());
        if let Ok(p) = self.profile() {
            roots.extend(p.enabled().map(|m| self.mods_dir().join(m)));
        }
        roots
    }

    /// Runs a tool in the virtual view and waits for it.
    pub fn run_tool(&self, id: &str, extra_args: &[String], mode: Option<Mode>) -> Result<ToolReport> {
        let t = self.tool_spec(id)?;
        let exe = self.find_tool_exe(&t).ok_or_else(|| {
            Error::invalid(format!(
                "{} was not found{}; add its folder to tool_paths in config.toml",
                t.name,
                t.homepage.as_deref().map(|h| format!(" (get it from {h})")).unwrap_or_default()
            ))
        })?;
        let (target, output_mod) = match t.output {
            ToolOutput::Overwrite => (Target { upper: self.overwrite_dir(), exclude: None }, None),
            ToolOutput::GeneratedMod => {
                let name = generated_name(&t.name);
                self.ensure_generated_mod(&name, &t.id)?;
                (Target { upper: self.mods_dir().join(&name), exclude: Some(name.clone()) }, Some(name))
            }
        };
        let mode = if t.needs_mount {
            if !crate::launch::mount_available() {
                let needs =
                    if cfg!(windows) { "WinFsp (winget install WinFsp.WinFsp)" } else { "FUSE (the fuse3 package)" };
                return Err(Error::invalid(format!(
                    "{} only sees your mods in a mounted view, which needs {needs}",
                    t.name
                )));
            }
            Mode::Mount
        } else {
            self.launch_mode(mode)
        };
        // `{data}`: a folder of the tool's own under the library, for tools
        // that keep settings (so a launch from Loom leaves their normal ones alone).
        let data = self.library_dir().join("tool-data").join(&t.id);
        let uses_data = !t.seed.is_empty() || t.args.iter().any(|a| a.contains("{data}"));
        if uses_data {
            std::fs::create_dir_all(&data).ctx(|| format!("creating {}", data.display()))?;
        }
        let view = if mode == Mode::Mount { self.mountpoint() } else { self.root().to_path_buf() };
        // What the tool reads must name folders the way it sees them: under
        // Proton that is Wine's `Z:\…`, not the Linux path.
        let view_shown = self.guest_path(&view);
        let data_shown = self.guest_path(&data);
        for seed in &t.seed {
            let file = data.join(&seed.file);
            if !file.exists() {
                std::fs::write(&file, seed.content.replace("{game}", &view_shown))
                    .ctx(|| format!("writing {}", file.display()))?;
            }
        }
        for patch in &t.patch {
            let Some(file) = exe.parent().map(|d| d.join(&patch.file)) else { continue };
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            if text.contains(&patch.find) {
                let with = patch.replace.replace("{game}", &view_shown);
                std::fs::write(&file, text.replacen(&patch.find, &with, 1))
                    .ctx(|| format!("writing {}", file.display()))?;
            }
        }
        let mut args: Vec<String> =
            t.args.iter().map(|a| self.expand_user_paths(&a.replace("{data}", &data_shown))).collect();
        args.extend(extra_args.iter().cloned());
        // Tools that sort or read plugins (LOOT, xEdit, DynDOLOD) take the
        // order from the game's Plugins.txt: put the profile's there.
        if self.has_load_order() {
            self.deploy_load_order()?;
        }
        // A tool that ships inside a mod (BodySlide, Nemesis) reads the files
        // next to it, and other mods add to those folders (slider sets,
        // patches). In the mounted view it sees them all, so it runs from there.
        let in_view = (mode == Mode::Mount).then(|| exe.strip_prefix(self.mods_dir()).ok()).flatten().and_then(|rel| {
            let mut parts = rel.components();
            parts.next(); // the mod's own folder
            let rel = parts.as_path().to_string_lossy().replace('\\', "/");
            (!rel.is_empty()).then_some(rel)
        });
        let run = if let Some(rel) = in_view {
            self.run_in_view(&rel, &args, None, &target, mode, None)?
        } else {
            let cwd = exe.parent().map(Path::to_path_buf);
            self.run_in_view(&exe.display().to_string(), &args, cwd.as_deref(), &target, mode, None)?
        };
        if let (Some(dir), Some(name), Some(parent)) = (&t.output_dir, &output_mod, exe.parent()) {
            self.collect_output(&crate::paths::join_rel(parent, dir), &self.mods_dir().join(name))?;
        }
        Ok(ToolReport { tool: t.id, run, output_mod })
    }

    /// Moves what a tool left in its own output folder into `mod_dir`'s data
    /// folder, replacing the mod's previous content. A folder holding only zips
    /// (DynDOLOD's "Zip and Exit") is unpacked instead. Nothing there: the mod
    /// is left as it was.
    fn collect_output(&self, out: &Path, mod_dir: &Path) -> Result<usize> {
        let files = crate::fsx::walk_files(out).unwrap_or_default();
        if files.is_empty() {
            return Ok(0);
        }
        let data = crate::paths::join_rel(mod_dir, self.spec().mods.data_dir.trim_matches('/'));
        if mod_dir.is_dir() {
            for entry in std::fs::read_dir(mod_dir).ctx(|| format!("reading {}", mod_dir.display()))?.flatten() {
                let p = entry.path();
                let gone = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
                gone.ctx(|| format!("clearing {}", p.display()))?;
            }
        }
        let zips_only = files.iter().all(|f| f.to_ascii_lowercase().ends_with(".zip"));
        for f in &files {
            let from = crate::paths::join_rel(out, f);
            if zips_only {
                crate::archive::extract(&from, &data)?;
                std::fs::remove_file(&from).ctx(|| format!("removing {}", from.display()))?;
                continue;
            }
            let to = crate::paths::join_rel(&data, f);
            if let Some(p) = to.parent() {
                std::fs::create_dir_all(p).ctx(|| format!("creating {}", p.display()))?;
            }
            if std::fs::rename(&from, &to).is_err() {
                std::fs::copy(&from, &to).ctx(|| format!("copying {f}"))?;
                std::fs::remove_file(&from).ctx(|| format!("removing {}", from.display()))?;
            }
        }
        // Leave the tool an empty output folder, as it expects on its next run.
        for entry in std::fs::read_dir(out).ctx(|| format!("reading {}", out.display()))?.flatten() {
            if entry.path().is_dir() {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        Ok(files.len())
    }

    /// Creates the generated mod (at the top of the profile, enabled) if needed.
    pub(crate) fn ensure_generated_mod(&self, name: &str, tool: &str) -> Result<()> {
        let dir = self.mods_dir().join(name);
        if !dir.is_dir() {
            std::fs::create_dir_all(&dir)
                .map_err(|e| Error::Io { context: format!("creating {}", dir.display()), source: e })?;
            let meta = ModMeta { generated_by: Some(tool.into()), installed: now(), ..ModMeta::default() };
            self.set_mod_meta(name, &meta)?;
            let active = self.active_profile().to_owned();
            self.for_each_profile(|p, profile| profile.insert(name, p == active, 0))?;
        }
        Ok(())
    }

    /// Moves everything in the overwrite folder into a (new or existing) mod.
    pub fn overwrite_to_mod(&self, name: &str) -> Result<usize> {
        if !crate::paths::is_safe_name(name) {
            return Err(Error::invalid(format!("{name:?} is not a valid mod name")));
        }
        let ow = self.overwrite_dir();
        let files = crate::fsx::walk_files(&ow).unwrap_or_default();
        if files.is_empty() {
            return Ok(0);
        }
        let dest = self.mods_dir().join(name);
        for f in &files {
            let to = crate::paths::join_rel(&dest, f);
            if let Some(p) = to.parent() {
                std::fs::create_dir_all(p)
                    .map_err(|e| Error::Io { context: format!("creating {}", p.display()), source: e })?;
            }
            std::fs::rename(crate::paths::join_rel(&ow, f), &to)
                .map_err(|e| Error::Io { context: format!("moving {f}"), source: e })?;
        }
        let _ = std::fs::remove_dir_all(&ow);
        if self.mod_meta(name).map_or(true, |m| m.installed == 0) {
            self.set_mod_meta(
                name,
                &ModMeta { source: Some("overwrite".into()), installed: now(), ..ModMeta::default() },
            )?;
        }
        let active = self.active_profile().to_owned();
        self.for_each_profile(|p, profile| profile.insert(name, p == active, 0))?;
        Ok(files.len())
    }
}

/// `Generated - <tool name>`, made folder-safe.
pub fn generated_name(tool: &str) -> String {
    let clean: String =
        tool.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    format!("Generated - {}", clean.trim())
}

/// How deep below a search folder a tool's executable may be.
const SEARCH_DEPTH: usize = 3;

/// The tool executables found below each search folder, walked once per
/// folder however many tools are looked up in it.
struct ExeIndex {
    /// The executable names looked for, lowercased.
    wanted: Vec<String>,
    /// Per folder: each wanted name (lowercased) and where it was first met.
    /// Lower walk positions are found first.
    roots: HashMap<PathBuf, HashMap<String, (usize, PathBuf)>>,
}

impl ExeIndex {
    fn new<'a>(names: impl IntoIterator<Item = &'a String>) -> Self {
        Self { wanted: names.into_iter().map(|n| n.to_lowercase()).collect(), roots: HashMap::new() }
    }

    /// The first of `names` met below `root`: a folder's files before its
    /// subfolders, subfolders in listing order.
    fn find(&mut self, root: &Path, names: &[String]) -> Option<PathBuf> {
        let wanted = &self.wanted;
        let found = self.roots.entry(root.to_path_buf()).or_insert_with(|| {
            let mut found = HashMap::new();
            walk(root, SEARCH_DEPTH, wanted, &mut 0, &mut found);
            found
        });
        names.iter().filter_map(|n| found.get(&n.to_lowercase())).min_by_key(|(pos, _)| *pos).map(|(_, p)| p.clone())
    }
}

fn walk(dir: &Path, depth: usize, wanted: &[String], pos: &mut usize, found: &mut HashMap<String, (usize, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut subdirs = Vec::new();
    for e in rd.flatten() {
        // The listing carries the entry's type: no extra `stat` per entry.
        let Ok(ft) = e.file_type() else { continue };
        // Symlinks and junctions are followed, the way the game sees them.
        let (is_dir, is_file) = if ft.is_symlink() {
            let p = e.path();
            (p.is_dir(), p.is_file())
        } else {
            (ft.is_dir(), ft.is_file())
        };
        if is_dir {
            subdirs.push(e.path());
        } else if is_file {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if wanted.contains(&name) {
                *pos += 1;
                found.entry(name).or_insert_with(|| (*pos, e.path()));
            }
        }
    }
    if depth > 0 {
        for d in subdirs {
            walk(&d, depth - 1, wanted, pos, found);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(generated_name("xTranslator"), "Generated - xTranslator");
        assert_eq!(generated_name("SSE: AT"), "Generated - SSE_ AT");
    }

    #[test]
    fn a_tools_own_output_folder_becomes_the_generated_mod() {
        let w = crate::testutil::world();
        let out = w.root.join("DynDOLOD_Output");
        let mod_dir = w.game.mods_dir().join("Generated - DynDOLOD");
        std::fs::create_dir_all(mod_dir.join("Data")).unwrap();
        std::fs::write(mod_dir.join("Data/stale.esp"), b"old run").unwrap();
        std::fs::create_dir_all(out.join("meshes")).unwrap();
        std::fs::write(out.join("DynDOLOD.esp"), b"esp").unwrap();
        std::fs::write(out.join("meshes/a.nif"), b"nif").unwrap();

        assert_eq!(w.game.collect_output(&out, &mod_dir).unwrap(), 2);
        assert_eq!(std::fs::read(mod_dir.join("Data/DynDOLOD.esp")).unwrap(), b"esp");
        assert!(mod_dir.join("Data/meshes/a.nif").is_file());
        assert!(!mod_dir.join("Data/stale.esp").exists(), "the previous run is replaced");
        assert!(out.is_dir() && crate::fsx::walk_files(&out).unwrap().is_empty());
        // An empty output folder (the tool was closed early) keeps the mod.
        assert_eq!(w.game.collect_output(&out, &mod_dir).unwrap(), 0);
        assert!(mod_dir.join("Data/DynDOLOD.esp").is_file());
    }

    #[test]
    fn a_zipped_output_is_unpacked() {
        let w = crate::testutil::world();
        let out = w.root.join("TexGen_Output");
        std::fs::create_dir_all(&out).unwrap();
        let zip = out.join("TexGen_Output.zip");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
            z.start_file("textures/lod/a.dds", zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, b"dds").unwrap();
            z.finish().unwrap();
        }
        let mod_dir = w.game.mods_dir().join("Generated - TexGen");
        assert_eq!(w.game.collect_output(&out, &mod_dir).unwrap(), 1);
        assert_eq!(std::fs::read(mod_dir.join("Data/textures/lod/a.dds")).unwrap(), b"dds");
        assert!(!zip.exists());
    }

    #[test]
    fn user_folders_in_arguments_are_expanded() {
        let w = crate::testutil::world();
        let home = dirs::home_dir().unwrap();
        assert_eq!(
            w.game.expand_user_paths("-I:%USERPROFILE%/Test Game/Skyrim.ini"),
            format!("-I:{}", crate::paths::join_rel(&home, "Test Game/Skyrim.ini").display())
        );
        assert_eq!(w.game.expand_user_paths("-sse"), "-sse");
        assert_eq!(w.game.expand_user_paths("-D:{game}/Data"), "-D:{game}/Data");
    }
}
