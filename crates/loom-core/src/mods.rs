//! Mods: installing (with plugin-driven layout detection and case
//! normalization), listing, removing, renaming, and file conflicts.
//!
//! A mod is a folder under `games/<id>/mods/<name>/` laid out **relative to
//! the game root** (`Data/textures/x.dds`, `skse64_loader.exe`) and nothing
//! else — it is projected into the game as is. Where it came from lives in
//! `games/<id>/meta/<name>.toml`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use loom_plugin::{Fallback, ModLayout};
use serde::{Deserialize, Serialize};

use crate::error::{Context, Error, Result};
use crate::fsx;
use crate::library::{Game, read_toml, write_toml};
use crate::paths::{fold, glob_match, join_rel};

/// Legacy in-folder metadata name; ignored when listing mod files.
pub const META_FILE: &str = "loom-mod.toml";

/// Where a mod came from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Archive or folder it was installed from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nexus: Option<NexusRef>,
    /// Set for mods a tool produced (`Generated: xTranslator`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_by: Option<String>,
    /// Mod this one patches or translates; kept right above it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patches: Option<String>,
    /// Unix seconds.
    #[serde(default)]
    pub installed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NexusRef {
    pub game: String,
    pub mod_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<u64>,
    /// The file's name on Nexus ("Icy Mesh Remaster - Meshes"): tells a new
    /// build of the same file from another main file of the mod.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
}

/// A mod as listed in the active profile.
#[derive(Debug, Clone, Serialize)]
pub struct ModInfo {
    pub name: String,
    /// 0 = highest priority.
    pub priority: usize,
    pub enabled: bool,
    pub files: usize,
    pub bytes: u64,
    pub meta: ModMeta,
    /// The folder is missing from disk.
    pub missing: bool,
}

/// Mod folder names on disk, sorted.
pub fn list_names(mods_dir: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    if mods_dir.is_dir() {
        for e in std::fs::read_dir(mods_dir).ctx(|| format!("reading {}", mods_dir.display()))? {
            let e = e.ctx(|| format!("reading {}", mods_dir.display()))?;
            let name = e.file_name().to_string_lossy().into_owned();
            if e.path().is_dir() && !name.starts_with('.') {
                out.push(name);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// What [`Game::install_mod`] did.
#[derive(Debug, Clone, Serialize)]
pub struct Installed {
    pub name: String,
    pub files: usize,
    /// How the archive was mapped (`"pack/Data" → Data`, …).
    pub layout: Vec<String>,
    pub replaced: bool,
    /// What the archive's FOMOD installer was asked and what was answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fomod: Option<FomodSummary>,
    /// What ended up in the mod, so nothing has to be listed afterwards.
    pub contents: Contents,
    /// Things that went differently than asked (an installer that was ignored…).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// The downloaded archive was deleted once installed (see `Config::keep_downloads`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub archive_removed: bool,
    /// The archive was a program that must not sit in the game folder
    /// (`outside_game` in its plugin): it went here instead of becoming a mod.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_dir: Option<PathBuf>,
}

/// The answers given to an archive's FOMOD installer.
#[derive(Debug, Clone, Serialize)]
pub struct FomodSummary {
    pub name: String,
    /// `Group: Option (why)` for every option installed.
    pub chosen: Vec<String>,
    /// Groups where nothing told the options apart and the first was used;
    /// answer with `choices` (see `loom_fomod_options`) if that is wrong.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub guessed: Vec<String>,
    /// Choices that named options of steps that never showed up.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unused_choices: Vec<String>,
    /// Files the installer listed that the archive doesn't have.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
}

/// A short inventory of an installed mod.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Contents {
    /// Folders (two levels) and root files.
    pub top_level: Vec<String>,
    /// Load-order plugin files (`.esp`, `.esm`, `.esl`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub plugins: Vec<String>,
    /// Native plugins and libraries.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dlls: Vec<String>,
}

/// Options for [`Game::install_mod`].
#[derive(Debug, Clone, Default)]
pub struct InstallOptions {
    pub name: Option<String>,
    pub replace: bool,
    pub meta: ModMeta,
    /// Answers for the archive's FOMOD installer: option names, or
    /// `Group > Option`. Groups left out are decided automatically.
    pub choices: Vec<String>,
    /// Ignore a FOMOD installer and lay the archive out by its folders.
    pub no_fomod: bool,
}

impl Game {
    /// Mods in the active profile's order, plus any mod folder the profile
    /// doesn't list yet (appended, disabled).
    pub fn mods(&self) -> Result<Vec<ModInfo>> {
        let profile = self.profile()?;
        let on_disk = list_names(&self.mods_dir())?;
        let mut out = Vec::new();
        for (i, m) in profile.mods.iter().enumerate() {
            out.push(self.mod_info(&m.name, i, m.enabled));
        }
        for name in on_disk.iter().filter(|n| profile.position(n).is_none()) {
            out.push(self.mod_info(name, out.len(), false));
        }
        Ok(out)
    }

    fn mod_info(&self, name: &str, priority: usize, enabled: bool) -> ModInfo {
        let dir = self.mods_dir().join(name);
        let (mut files, mut bytes) = fsx::file_stats(&dir);
        if let Some(meta) = std::fs::metadata(dir.join(META_FILE)).ok().filter(std::fs::Metadata::is_file) {
            files -= 1;
            bytes -= meta.len();
        }
        ModInfo {
            name: name.into(),
            priority,
            enabled,
            files,
            bytes,
            meta: read_toml(&self.meta_path(name)).unwrap_or_default(),
            missing: !dir.is_dir(),
        }
    }

    fn meta_path(&self, name: &str) -> PathBuf {
        self.library_dir().join("meta").join(format!("{name}.toml"))
    }

    pub fn mod_meta(&self, name: &str) -> Result<ModMeta> {
        self.mod_dir(name)?;
        Ok(read_toml(&self.meta_path(name)).unwrap_or_default())
    }

    pub fn set_mod_meta(&self, name: &str, meta: &ModMeta) -> Result<()> {
        self.mod_dir(name)?;
        write_toml(&self.meta_path(name), meta)
    }

    pub fn mod_dir(&self, name: &str) -> Result<PathBuf> {
        let d = self.mods_dir().join(name);
        if d.is_dir() { Ok(d) } else { Err(Error::UnknownMod(name.into())) }
    }

    /// Installs an archive or folder as a mod. It goes to the top of the
    /// active profile, enabled, and to the top of every other profile, disabled.
    pub fn install_mod(&self, source: &Path, opts: &InstallOptions) -> Result<Installed> {
        let name = opts.name.clone().unwrap_or_else(|| crate::archive::stem(source));
        if !crate::paths::is_safe_name(&name) {
            return Err(Error::invalid(format!("{name:?} is not a valid mod name; pass --name")));
        }
        if !source.exists() {
            return Err(Error::invalid(format!("{} does not exist", source.display())));
        }
        let mods = self.mods_dir();
        let target = mods.join(&name);
        let replaced = target.exists();
        if replaced && !opts.replace {
            return Err(Error::invalid(format!("mod {name:?} is already installed (use replace)")));
        }
        let staging = crate::plugins::tempdir(&mods)?;
        let built = crate::plugins::tempdir(&mods)?;
        let result = self.place_content(source, &staging, &built, &name, opts);
        let _ = std::fs::remove_dir_all(&staging);
        let placed = match result {
            Ok(v) => v,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&built);
                return Err(e);
            }
        };
        if let Some(folder) = self.outside_game_folder(&placed)? {
            let result = self.install_tool(source, opts, &built, &folder, placed);
            let _ = std::fs::remove_dir_all(&built);
            return result;
        }
        if replaced {
            std::fs::remove_dir_all(&target).ctx(|| format!("replacing {}", target.display()))?;
        }
        std::fs::rename(&built, &target).ctx(|| format!("moving the mod into {}", target.display()))?;
        let mut meta = opts.meta.clone();
        meta.source.get_or_insert_with(|| source.display().to_string());
        meta.installed = now();
        write_toml(&self.meta_path(&name), &meta)?;
        let active = self.active_profile().to_owned();
        self.for_each_profile(|p, profile| profile.insert(&name, p == active, 0))?;
        let archive_removed = self.drop_installed_archive(source, &meta, placed.fomod.as_ref());
        Ok(Installed {
            name,
            files: placed.rels.len(),
            layout: placed.layout,
            replaced,
            fomod: placed.fomod,
            contents: placed.contents,
            warnings: placed.warnings,
            archive_removed,
            tool_dir: None,
        })
    }

    /// The folder (relative to the built mod) of an `outside_game` tool when
    /// the archive holds nothing else.
    fn outside_game_folder(&self, placed: &Placed) -> Result<Option<String>> {
        let exes: Vec<String> = self
            .tool_specs()?
            .into_iter()
            .filter(|t| t.outside_game)
            .flat_map(|t| t.exe)
            .map(|e| e.to_ascii_lowercase())
            .collect();
        let Some(exe) = placed.rels.values().find(|r| {
            let file = r.rsplit('/').next().unwrap_or(r);
            exes.contains(&file.to_ascii_lowercase())
        }) else {
            return Ok(None);
        };
        let folder = exe.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
        let inside = |r: &String| folder.is_empty() || r.len() > folder.len() && r.starts_with(&format!("{folder}/"));
        Ok(placed.rels.values().all(inside).then_some(folder))
    }

    /// Moves an `outside_game` tool from `built/folder` to
    /// [`crate::library::Loom::programs_dir`], where [`Game::find_tool_exe`] looks.
    fn install_tool(
        &self,
        source: &Path,
        opts: &InstallOptions,
        built: &Path,
        folder: &str,
        placed: Placed,
    ) -> Result<Installed> {
        let name = folder
            .rsplit('/')
            .next()
            .filter(|n| !n.is_empty() && *n != "Data")
            .map_or_else(|| opts.name.clone().unwrap_or_else(|| crate::archive::stem(source)), str::to_owned);
        let tools = self.loom.programs_dir();
        std::fs::create_dir_all(&tools).ctx(|| format!("creating {}", tools.display()))?;
        let dest = tools.join(&name);
        let replaced = dest.exists();
        if replaced {
            std::fs::remove_dir_all(&dest).ctx(|| format!("replacing {}", dest.display()))?;
        }
        let from = if folder.is_empty() { built.to_path_buf() } else { built.join(folder) };
        std::fs::rename(&from, &dest).ctx(|| format!("moving the program into {}", dest.display()))?;
        let mut meta = opts.meta.clone();
        meta.source.get_or_insert_with(|| source.display().to_string());
        let archive_removed = self.drop_installed_archive(source, &meta, placed.fomod.as_ref());
        let mut layout = placed.layout;
        layout.push(format!(
            "a program that must stay outside the game folder: installed to {} (not as a mod)",
            dest.display()
        ));
        Ok(Installed {
            name,
            files: placed.rels.len(),
            layout,
            replaced,
            fomod: placed.fomod,
            contents: Contents::default(),
            warnings: placed.warnings,
            archive_removed,
            tool_dir: Some(dest),
        })
    }

    /// Deletes the archive a mod was just installed from, so a mod is not kept twice (once packed, once
    /// installed). It stays when [`crate::config::Config::keep_downloads`] is on, when it is not one of
    /// Loom's own downloads (an archive the user picked is theirs), when it can't be downloaded again (no
    /// Nexus file), or when FOMOD answers were guessed: changing them reads the archive again.
    fn drop_installed_archive(&self, source: &Path, meta: &ModMeta, fomod: Option<&FomodSummary>) -> bool {
        if self.loom.config.keep_downloads
            || meta.nexus.as_ref().is_none_or(|n| n.file_id.is_none())
            || fomod.is_some_and(|f| !f.guessed.is_empty())
            || !source.is_file()
        {
            return false;
        }
        let downloads = self.downloads_dir().canonicalize();
        let in_downloads = matches!(
            (source.parent().map(Path::canonicalize), downloads),
            (Some(Ok(dir)), Ok(downloads)) if dir == downloads
        );
        in_downloads && std::fs::remove_file(source).is_ok()
    }

    /// Extracts `source` into `staging` and places its content into `built`:
    /// by the FOMOD installer when the archive has one, else by its folders.
    fn place_content(
        &self,
        source: &Path,
        staging: &Path,
        built: &Path,
        name: &str,
        opts: &InstallOptions,
    ) -> Result<Placed> {
        crate::archive::extract(source, staging)?;
        let spec = self.spec();
        let mut case = CaseMap::default();
        case.learn_dir(self.root(), &spec.mods)?;
        for other in list_names(&self.mods_dir())? {
            if other != name {
                case.learn_mod(&self.mods_dir().join(other))?;
            }
        }
        let mut placed = Placed::default();

        let installer = if opts.no_fomod { None } else { crate::fomod::find(staging) };
        if installer.is_none() && !opts.choices.is_empty() {
            return Err(Error::invalid(
                "choices were given but the archive has no FOMOD installer (fomod/ModuleConfig.xml)",
            ));
        }
        if let Some(src) = installer {
            match crate::fomod::load(&src.config) {
                Ok(fomod) => {
                    let outcome = fomod.resolve(&self.fomod_env(), &opts.choices)?;
                    let mut missing = Vec::new();
                    for c in &outcome.copies {
                        let Some(from) = crate::paths::find_ci_path(&src.base, &c.from) else {
                            missing.push(c.from.clone());
                            continue;
                        };
                        if from.is_dir() {
                            for rel in fsx::walk_files(&from).ctx(|| format!("reading {}", from.display()))? {
                                let to = place_in_layout(&spec.mods, &join_prefix(&c.to, &rel));
                                put(&mut placed, &mut case, built, &join_rel(&from, &rel), &to)?;
                            }
                        } else {
                            let to = place_in_layout(&spec.mods, &c.to);
                            put(&mut placed, &mut case, built, &from, &to)?;
                        }
                    }
                    if placed.rels.is_empty() {
                        // Laying the archive out by its folders would install
                        // every option at once: all of a patch hub's patches,
                        // or a sky mod's alternatives on top of each other.
                        let open: Vec<String> = outcome
                            .steps
                            .iter()
                            .flat_map(|s| &s.groups)
                            .filter(|g| !g.options.iter().any(|o| o.selected))
                            .map(|g| format!("{:?}", g.name))
                            .collect();
                        return Err(Error::invalid(format!(
                            "the FOMOD installer {:?} selects no files with these answers{}. Nothing in it may \
                             apply to this setup (a patch hub for mods that are not installed); otherwise answer \
                             its questions with choices (loom_fomod_options lists them)",
                            fomod.name,
                            if open.is_empty() { String::new() } else { format!("; unanswered: {}", open.join(", ")) }
                        )));
                    }
                    missing.sort();
                    missing.dedup();
                    placed.layout.push(format!("FOMOD installer {:?}", fomod.name));
                    placed.fomod = Some(FomodSummary {
                        name: fomod.name.clone(),
                        chosen: outcome.chosen(),
                        guessed: outcome.ambiguous(),
                        unused_choices: outcome.unused_choices.clone(),
                        missing,
                    });
                }
                Err(e) if opts.choices.is_empty() => {
                    placed.warnings.push(format!("the FOMOD installer was ignored: {e}"));
                }
                Err(e) => return Err(e),
            }
        }

        if placed.rels.is_empty() {
            let plan = plan_layout(staging, &spec.mods, name);
            for (from, prefix) in &plan.mappings {
                for rel in fsx::walk_files(from).ctx(|| format!("reading {}", from.display()))? {
                    put(&mut placed, &mut case, built, &join_rel(from, &rel), &join_prefix(prefix, &rel))?;
                }
            }
            placed.layout.extend(plan.describe);
        }
        if placed.rels.is_empty() {
            return Err(Error::invalid(format!("{} contains no files", source.display())));
        }
        placed.contents = self.contents_of(placed.rels.values());
        Ok(placed)
    }

    /// What FOMOD conditions are evaluated against: the game's version and
    /// the files the game or enabled mods provide.
    pub(crate) fn fomod_env(&self) -> crate::fomod::Env<'_> {
        let data = self.spec().mods.data_dir.trim_matches('/').to_owned();
        crate::fomod::Env {
            game_name: &self.spec().name,
            runtime: self.runtime(),
            has_file: Box::new(move |f: &str| self.provider_of(&join_prefix(&data, f)).is_some()),
        }
    }

    /// A short inventory from the relative paths of a mod's files.
    fn contents_of<'a>(&self, rels: impl Iterator<Item = &'a String>) -> Contents {
        const CAP: usize = 16;
        let plugin_ext: Vec<String> = self
            .spec()
            .load_order
            .as_ref()
            .map(|lo| lo.extensions.iter().map(|e| e.to_ascii_lowercase()).collect())
            .unwrap_or_default();
        let (mut top, mut plugins, mut dlls) = (BTreeMap::new(), Vec::new(), Vec::new());
        for rel in rels {
            let parts: Vec<&str> = rel.split('/').collect();
            let shown =
                if parts.len() <= 1 { rel.clone() } else { format!("{}/", parts[..parts.len().min(3) - 1].join("/")) };
            top.entry(fold(&shown)).or_insert(shown);
            let file = parts.last().copied().unwrap_or("");
            let ext = file.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
            if plugin_ext.contains(&ext) && parts.len() <= 2 {
                plugins.push(file.to_owned());
            } else if ext == "dll" {
                dlls.push(file.to_owned());
            }
        }
        let capped = |mut v: Vec<String>| {
            v.sort_by_key(|s| s.to_lowercase());
            let extra = v.len().saturating_sub(CAP);
            v.truncate(CAP);
            if extra > 0 {
                v.push(format!("… and {extra} more"));
            }
            v
        };
        Contents { top_level: capped(top.into_values().collect()), plugins: capped(plugins), dlls: capped(dlls) }
    }

    /// Deletes a mod's folder and drops it from every profile.
    pub fn remove_mod(&self, name: &str) -> Result<()> {
        let dir = self.mod_dir(name)?;
        std::fs::remove_dir_all(&dir).ctx(|| format!("removing {}", dir.display()))?;
        let _ = std::fs::remove_file(self.meta_path(name));
        self.for_each_profile(|_, p| p.remove(name))
    }

    pub fn rename_mod(&self, from: &str, to: &str) -> Result<()> {
        if !crate::paths::is_safe_name(to) {
            return Err(Error::invalid(format!("{to:?} is not a valid mod name")));
        }
        let src = self.mod_dir(from)?;
        let dst = self.mods_dir().join(to);
        if dst.exists() {
            return Err(Error::invalid(format!("a mod named {to:?} already exists")));
        }
        std::fs::rename(&src, &dst).ctx(|| format!("renaming {from}"))?;
        let _ = std::fs::rename(self.meta_path(from), self.meta_path(to));
        self.for_each_profile(|_, p| p.rename(from, to))
    }

    pub fn set_mod_enabled(&self, name: &str, enabled: bool) -> Result<()> {
        self.mod_dir(name)?;
        let mut p = self.profile()?;
        if p.position(name).is_none() {
            p.insert(name, enabled, p.mods.len());
        }
        p.set_enabled(name, enabled)?;
        self.save_profile(&p)
    }

    pub fn move_mod(&self, name: &str, index: usize) -> Result<()> {
        let mut p = self.profile()?;
        p.move_to(name, index)?;
        self.save_profile(&p)
    }

    /// Every file the enabled mods provide, by lowercase path: the path as
    /// written and the mods that have it, highest priority first.
    pub(crate) fn file_providers(&self) -> Result<BTreeMap<String, (String, Vec<String>)>> {
        let profile = self.profile()?;
        let mut providers: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
        for name in profile.enabled() {
            for rel in fsx::walk_files(&self.mods_dir().join(name)).unwrap_or_default() {
                if rel == META_FILE {
                    continue;
                }
                providers.entry(fold(&rel)).or_insert_with(|| (rel.clone(), Vec::new())).1.push(name.to_owned());
            }
        }
        Ok(providers)
    }

    /// Files provided by more than one enabled mod, with the winner first.
    pub fn conflicts(&self) -> Result<Vec<Conflict>> {
        Ok(conflicts_in(self.file_providers()?))
    }

    /// The files of one mod (paths relative to the game root), optionally only
    /// those matching `filter` (a `*`/`?` pattern, or a part of the path), at
    /// most `limit`. Lets a mod be checked without a shell.
    pub fn mod_files(&self, name: &str, filter: Option<&str>, limit: usize) -> Result<ModFiles> {
        let dir = self.mod_dir(name)?;
        let all: Vec<String> = fsx::walk_files(&dir).ctx(|| format!("reading {}", dir.display()))?;
        let all = all.into_iter().filter(|f| f != META_FILE);
        let wanted = |f: &String| match filter.map(str::trim).filter(|x| !x.is_empty()) {
            None => true,
            Some(pat) if pat.contains(['*', '?']) => {
                glob_match(pat, f) || f.rsplit('/').next().is_some_and(|n| glob_match(pat, n))
            }
            Some(part) => f.to_lowercase().contains(&part.to_lowercase()),
        };
        let matching: Vec<String> = all.filter(wanted).collect();
        let total = matching.len();
        Ok(ModFiles { name: name.to_owned(), total, files: matching.into_iter().take(limit.max(1)).collect() })
    }

    /// The questions a FOMOD installer asks, and the answers that would be
    /// given (`choices` plus automatic ones), for an archive or folder. `None`
    /// when it has no installer.
    pub fn fomod_options(&self, source: &Path, choices: &[String]) -> Result<Option<crate::fomod::Outcome>> {
        if !source.exists() {
            return Err(Error::invalid(format!("{} does not exist", source.display())));
        }
        let tmp = crate::plugins::tempdir(&self.mods_dir())?;
        let result = (|| {
            crate::archive::extract_installer(source, &tmp)?;
            let root = if source.is_dir() { source } else { tmp.as_path() };
            let Some(found) = crate::fomod::find(root) else { return Ok(None) };
            let fomod = crate::fomod::load(&found.config)?;
            Ok(Some(fomod.resolve(&self.fomod_env(), choices)?))
        })();
        let _ = std::fs::remove_dir_all(&tmp);
        result
    }

    /// [`Game::fomod_options`] for the archive an installed mod came from.
    pub fn fomod_options_for_mod(&self, name: &str, choices: &[String]) -> Result<Option<crate::fomod::Outcome>> {
        let meta = self.mod_meta(name)?;
        let source = meta.source.as_deref().map(PathBuf::from).filter(|p| p.exists()).ok_or_else(|| {
            Error::invalid(format!("the archive {name:?} was installed from is gone; pass the archive path"))
        })?;
        self.fomod_options(&source, choices)
    }
}

/// The files more than one mod provides.
pub(crate) fn conflicts_in(providers: BTreeMap<String, (String, Vec<String>)>) -> Vec<Conflict> {
    providers
        .into_values()
        .filter(|(_, mods)| mods.len() > 1)
        .map(|(path, mut mods)| {
            let winner = mods.remove(0);
            Conflict { path, winner, losers: mods }
        })
        .collect()
}

/// A mod's files, as asked for.
#[derive(Debug, Clone, Serialize)]
pub struct ModFiles {
    pub name: String,
    /// Files matching, before `limit`.
    pub total: usize,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Conflict {
    pub path: String,
    pub winner: String,
    pub losers: Vec<String>,
}

pub(crate) fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
}

// ---------------------------------------------------------------- layout

/// `(folder in the extracted archive, destination prefix relative to the game root)`.
#[derive(Debug, Default)]
struct Plan {
    mappings: Vec<(PathBuf, String)>,
    describe: Vec<String>,
}

fn entries(dir: &Path) -> Vec<std::fs::DirEntry> {
    std::fs::read_dir(dir).map(|rd| rd.flatten().collect()).unwrap_or_default()
}

/// `true` if `marker` (a name/glob, or a relative path whose last part may be
/// a glob) exists directly in `dir`.
fn has_marker(dir: &Path, marker: &str) -> bool {
    let (parent, last) = match marker.rsplit_once('/') {
        Some((p, l)) => (find_ci(dir, p), l),
        None => (Some(dir.to_path_buf()), marker),
    };
    parent.is_some_and(|p| entries(&p).iter().any(|e| glob_match(last, &e.file_name().to_string_lossy())))
}

fn find_ci(dir: &Path, rel: &str) -> Option<PathBuf> {
    crate::paths::find_ci_path(dir, rel)
}

fn rel_name(base: &Path, dir: &Path) -> String {
    let r = dir.strip_prefix(base).unwrap_or(dir).to_string_lossy().replace('\\', "/");
    if r.is_empty() { "(archive root)".into() } else { r }
}

/// Decides where an extracted archive's content goes (see [`ModLayout`]).
fn plan_layout(staging: &Path, layout: &ModLayout, mod_name: &str) -> Plan {
    let data_dir = layout.data_dir.trim_matches('/');
    let mut plan = Plan::default();

    if layout.fallback == Fallback::Package {
        // Every folder holding a data marker is a package placed under data_dir.
        let mut packages = Vec::new();
        collect_packages(staging, &layout.data_markers, 0, &mut packages);
        if packages.iter().any(|p| p == staging) {
            packages = vec![staging.to_path_buf()];
        }
        for p in packages {
            let folder =
                if p == staging { mod_name.to_owned() } else { p.file_name().unwrap().to_string_lossy().into_owned() };
            let dest = join_prefix(data_dir, &folder);
            plan.describe.push(format!("{} → {dest}", rel_name(staging, &p)));
            plan.mappings.push((p, dest));
        }
        if !plan.mappings.is_empty() {
            return plan;
        }
    } else {
        // Breadth-first: the shallowest folder that looks like the game root
        // or like the data folder decides.
        let mut level = vec![staging.to_path_buf()];
        for _ in 0..4 {
            for dir in &level {
                let is_root = layout.root_markers.iter().any(|m| has_marker(dir, m))
                    || (!data_dir.is_empty() && find_ci(dir, data_dir).is_some_and(|d| d.is_dir()));
                if is_root {
                    plan.describe.push(format!("{} → game root", rel_name(staging, dir)));
                    plan.mappings.push((dir.clone(), String::new()));
                    return plan;
                }
                if layout.data_markers.iter().any(|m| has_marker(dir, m)) {
                    let dest = data_dir.to_owned();
                    plan.describe.push(format!(
                        "{} → {}",
                        rel_name(staging, dir),
                        if dest.is_empty() { "game root".into() } else { dest.clone() }
                    ));
                    plan.mappings.push((dir.clone(), dest));
                    return plan;
                }
            }
            level = level
                .iter()
                .flat_map(|d| entries(d).into_iter().filter(|e| e.path().is_dir()).map(|e| e.path()))
                .collect();
            if level.is_empty() {
                break;
            }
        }
    }

    // Nothing recognizable: unwrap lone wrapper folders, then apply the fallback.
    let mut root = staging.to_path_buf();
    loop {
        let e = entries(&root);
        match e.as_slice() {
            [only] if only.path().is_dir() => root = only.path(),
            _ => break,
        }
    }
    let dest = match layout.fallback {
        Fallback::Root => String::new(),
        Fallback::Data | Fallback::Package => data_dir.to_owned(),
    };
    plan.describe.push(format!(
        "{} → {} (no known layout found)",
        rel_name(staging, &root),
        if dest.is_empty() { "game root".to_owned() } else { dest.clone() }
    ));
    plan.mappings.push((root, dest));
    plan
}

fn collect_packages(dir: &Path, markers: &[String], depth: usize, out: &mut Vec<PathBuf>) {
    if markers.iter().any(|m| has_marker(dir, m)) {
        out.push(dir.to_path_buf());
        return;
    }
    if depth >= 3 {
        return;
    }
    for e in entries(dir) {
        if e.path().is_dir() {
            collect_packages(&e.path(), markers, depth + 1, out);
        }
    }
}

/// What [`Game::place_content`] built.
#[derive(Default)]
struct Placed {
    /// `fold(path)` → path, relative to the game root, of every file placed.
    rels: BTreeMap<String, String>,
    layout: Vec<String>,
    fomod: Option<FomodSummary>,
    warnings: Vec<String>,
    contents: Contents,
}

/// Copies one file into the mod being built, using the casing other mods use.
fn put(placed: &mut Placed, case: &mut CaseMap, built: &Path, from: &Path, dest: &str) -> Result<()> {
    let dest = case.canonical(dest);
    let to = join_rel(built, &dest);
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p).ctx(|| format!("creating {}", p.display()))?;
    }
    // Copy, never move: a FOMOD may use one source for several destinations.
    std::fs::copy(from, &to).ctx(|| format!("placing {dest}"))?;
    placed.rels.insert(fold(&dest), dest);
    Ok(())
}

/// Where a path a FOMOD installer targets (relative to the game's data
/// folder) belongs in the game: under the data folder, unless it already
/// names it or is something the plugin says lives at the game root.
fn place_in_layout(layout: &ModLayout, to: &str) -> String {
    let data = layout.data_dir.trim_matches('/');
    let first = to.split('/').next().unwrap_or("");
    let names_data = !data.is_empty() && {
        let (t, d) = (fold(to), fold(data));
        t == d || t.starts_with(&format!("{d}/"))
    };
    let is_root = layout.root_markers.iter().any(|m| !m.contains('/') && glob_match(m, first));
    if data.is_empty() || names_data || is_root { to.to_owned() } else { join_prefix(data, to) }
}

fn join_prefix(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_owned(),
        (_, true) => a.to_owned(),
        _ => format!("{a}/{b}"),
    }
}

// ---------------------------------------------------------------- case

/// Canonical casing per folded path. The game folder and the mods already
/// installed decide; a new mod's `textures/` becomes the game's `Textures/`,
/// so the merged view never shows the same folder twice.
#[derive(Debug, Default)]
pub struct CaseMap {
    known: HashMap<String, String>,
}

impl CaseMap {
    /// Learns the game folder's top level and its data folder.
    fn learn_dir(&mut self, root: &Path, layout: &ModLayout) -> Result<()> {
        for e in entries(root) {
            let n = e.file_name().to_string_lossy().into_owned();
            self.known.entry(fold(&n)).or_insert(n);
        }
        let data = layout.data_dir.trim_matches('/');
        if !data.is_empty()
            && let Some(d) = find_ci(root, data)
        {
            let base = self.canonical(data);
            for f in fsx::walk_files(&d).ctx(|| format!("reading {}", d.display()))? {
                self.learn(&format!("{base}/{f}"));
            }
        }
        Ok(())
    }

    fn learn_mod(&mut self, dir: &Path) -> Result<()> {
        for f in fsx::walk_files(dir).ctx(|| format!("reading {}", dir.display()))? {
            if f != META_FILE {
                self.learn(&f);
            }
        }
        Ok(())
    }

    fn learn(&mut self, rel: &str) {
        let mut prefix = String::new();
        for part in rel.split('/') {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            self.known.entry(fold(&prefix)).or_insert_with(|| prefix.clone());
        }
    }

    /// `rel` with every known prefix replaced by its canonical casing;
    /// unknown parts are learned as given.
    pub fn canonical(&mut self, rel: &str) -> String {
        let mut out = String::new();
        for part in rel.split('/') {
            let candidate = if out.is_empty() { part.to_owned() } else { format!("{out}/{part}") };
            out.clone_from(self.known.entry(fold(&candidate)).or_insert(candidate));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(data: &str, data_markers: &[&str], root_markers: &[&str], fallback: Fallback) -> ModLayout {
        ModLayout {
            data_dir: data.into(),
            data_markers: data_markers.iter().map(|s| (*s).into()).collect(),
            root_markers: root_markers.iter().map(|s| (*s).into()).collect(),
            fallback,
        }
    }

    fn tree(root: &Path, files: &[&str]) {
        for f in files {
            let p = join_rel(root, f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
    }

    fn dests(plan: &Plan, staging: &Path) -> Vec<(String, String)> {
        plan.mappings.iter().map(|(p, d)| (rel_name(staging, p), d.clone())).collect()
    }

    #[test]
    #[allow(clippy::many_single_char_names)]
    fn bethesda_layouts() {
        let l = layout("Data", &["meshes", "textures", "*.esp"], &["skse64_*.dll"], Fallback::Data);
        let t = tempfile::tempdir().unwrap();
        // wrapper folder with data content
        let a = t.path().join("a");
        tree(&a, &["Cool Mod/textures/x.dds", "Cool Mod/cool.esp"]);
        assert_eq!(dests(&plan_layout(&a, &l, "m"), &a), [("Cool Mod".into(), "Data".into())]);
        // already has Data/
        let b = t.path().join("b");
        tree(&b, &["Data/meshes/x.nif"]);
        assert_eq!(dests(&plan_layout(&b, &l, "m"), &b), [("(archive root)".into(), String::new())]);
        // script extender: root marker in a versioned folder
        let c = t.path().join("c");
        tree(&c, &["skse64_2_02/skse64_1_6.dll", "skse64_2_02/skse64_loader.exe", "skse64_2_02/Data/Scripts/a.pex"]);
        assert_eq!(dests(&plan_layout(&c, &l, "m"), &c), [("skse64_2_02".into(), String::new())]);
        // unknown content falls back to Data after unwrapping
        let d = t.path().join("d");
        tree(&d, &["wrap/readme-only/notes.txt"]);
        assert_eq!(dests(&plan_layout(&d, &l, "m"), &d), [("wrap/readme-only".into(), "Data".into())]);
    }

    #[test]
    #[allow(clippy::many_single_char_names)]
    fn package_layouts() {
        let l = layout("Mods", &["manifest.json"], &[], Fallback::Package);
        let t = tempfile::tempdir().unwrap();
        let a = t.path().join("a");
        tree(&a, &["Pack/ModA/manifest.json", "Pack/ModB/manifest.json", "Pack/ModB/assets/x.png"]);
        let mut got = dests(&plan_layout(&a, &l, "pack"), &a);
        got.sort();
        assert_eq!(got, [("Pack/ModA".into(), "Mods/ModA".into()), ("Pack/ModB".into(), "Mods/ModB".into())]);
        let b = t.path().join("b");
        tree(&b, &["manifest.json", "x.dll"]);
        assert_eq!(dests(&plan_layout(&b, &l, "Solo"), &b), [("(archive root)".into(), "Mods/Solo".into())]);
    }

    #[test]
    fn case_map_prefers_known_casing() {
        let mut c = CaseMap::default();
        c.learn("Data/Textures/Armor/a.dds");
        assert_eq!(c.canonical("data/textures/armor/b.dds"), "Data/Textures/Armor/b.dds");
        assert_eq!(c.canonical("DATA/NewDir/x"), "Data/NewDir/x");
        assert_eq!(c.canonical("data/newdir/y"), "Data/NewDir/y");
    }

    // ------------------------------------------------------------ FOMOD installs

    use crate::testutil::world;

    /// A script-extender style installer: one build per game version.
    const BUILDS: &str = r#"<config><moduleName>Builds</moduleName>
<requiredInstallFiles><folder source="Required" destination="" /></requiredInstallFiles>
<installSteps><installStep name="Main"><optionalFileGroups>
<group name="DLL" type="SelectExactlyOne"><plugins>
<plugin name="AE 1.7"><files><folder source="AE/SKSE/Plugins" destination="SKSE/Plugins" /></files>
 <typeDescriptor><dependencyType><defaultType name="Optional"/><patterns>
  <pattern><dependencies><gameDependency version="1.7"/></dependencies><type name="Recommended"/></pattern>
 </patterns></dependencyType></typeDescriptor></plugin>
<plugin name="AE 1.6.1170 (GOG 1.6.1179)"><files><folder source="AE1170/SKSE/Plugins" destination="SKSE/Plugins" /></files>
 <typeDescriptor><dependencyType><defaultType name="Optional"/><patterns>
  <pattern><dependencies><gameDependency version="1.7"/></dependencies><type name="Optional"/></pattern>
  <pattern><dependencies><gameDependency version="1.6.1170"/></dependencies><type name="Recommended"/></pattern>
 </patterns></dependencyType></typeDescriptor></plugin>
<plugin name="SE 1.5.97"><files><folder source="SE/SKSE/Plugins" destination="SKSE/Plugins" /></files>
 <typeDescriptor><dependencyType><defaultType name="Optional"/><patterns>
  <pattern><dependencies><gameDependency version="1.5"/></dependencies><type name="Recommended"/></pattern>
 </patterns></dependencyType></typeDescriptor></plugin>
</plugins></group></optionalFileGroups></installStep></installSteps></config>"#;

    fn builds_source(w: &crate::testutil::World) -> PathBuf {
        w.folder(
            "Papyrus Extender",
            &[
                ("fomod/ModuleConfig.xml", BUILDS.as_bytes()),
                ("Required/Scripts/po3.pex", b"pex"),
                ("AE/SKSE/Plugins/po3.dll", b"ae"),
                ("AE1170/SKSE/Plugins/po3.dll", b"ae1170"),
                ("SE/SKSE/Plugins/po3.dll", b"se"),
            ],
        )
    }

    fn install(w: &crate::testutil::World, src: &Path, name: &str, choices: &[&str]) -> Result<Installed> {
        let opts = InstallOptions {
            name: Some(name.into()),
            replace: true,
            choices: choices.iter().map(|c| (*c).to_owned()).collect(),
            ..InstallOptions::default()
        };
        w.game.install_mod(src, &opts)
    }

    #[test]
    fn a_fomod_installs_the_build_for_the_games_version() {
        let w = world();
        let r = install(&w, &builds_source(&w), "Builds", &[]).unwrap();
        // Not the first folder (AE, for 1.7), not all of them: the build for 1.6.1179.
        assert_eq!(std::fs::read(w.mod_file("Builds", "Data/SKSE/Plugins/po3.dll")).unwrap(), b"ae1170");
        assert!(w.mod_file("Builds", "Data/Scripts/po3.pex").is_file(), "required files are installed too");
        assert!(!w.mod_file("Builds", "Data/fomod").exists(), "the installer itself is not part of the mod");
        assert_eq!(r.files, 2);
        let f = r.fomod.expect("the FOMOD is reported");
        assert_eq!(f.chosen.len(), 1);
        assert!(f.chosen[0].contains("1.6.1170") && f.chosen[0].contains("recommended"), "{:?}", f.chosen);
        assert!(f.guessed.is_empty() && f.missing.is_empty());
        assert_eq!(r.contents.dlls, ["po3.dll"]);
        assert!(r.contents.top_level.iter().any(|t| t == "Data/SKSE/"), "{:?}", r.contents.top_level);
    }

    #[test]
    fn choices_answer_the_installer() {
        let w = world();
        let src = builds_source(&w);
        install(&w, &src, "Builds", &["SE 1.5.97"]).unwrap();
        assert_eq!(std::fs::read(w.mod_file("Builds", "Data/SKSE/Plugins/po3.dll")).unwrap(), b"se");
        // A wrong answer is an error that lists the options, and installs nothing new.
        let e = install(&w, &src, "Other", &["Nothing Like This"]).unwrap_err().to_string();
        assert!(e.contains("has no option") && e.contains("DLL > AE 1.7"), "{e}");
        assert!(!w.game.mods_dir().join("Other").exists());
        // Answers for an archive without an installer are not silently dropped.
        let plain = w.folder("Plain", &[("meshes/a.nif", b"n")]);
        let e = install(&w, &plain, "Plain", &["Whatever"]).unwrap_err().to_string();
        assert!(e.contains("no FOMOD installer"), "{e}");
    }

    #[test]
    fn a_fomod_can_be_ignored() {
        let w = world();
        let opts = InstallOptions { name: Some("Raw".into()), no_fomod: true, ..InstallOptions::default() };
        let r = w.game.install_mod(&builds_source(&w), &opts).unwrap();
        assert!(r.fomod.is_none());
        // Laid out by folders alone, only the first one that looks like data is taken:
        // the very thing the installer exists to prevent.
        assert_eq!(r.files, 1);
        assert!(r.layout[0].ends_with("→ Data") && !r.layout[0].contains("FOMOD"), "{:?}", r.layout);
    }

    #[test]
    fn fomod_files_go_where_the_game_expects_them() {
        let w = world();
        let xml = r#"<config><moduleName>Placement</moduleName><requiredInstallFiles>
<folder source="data" destination="" />
<file source="loader/skse64_loader.exe" destination="skse64_loader.exe" />
<file source="esp/Thing.esp" destination="Data/Thing.esp" />
<file source="docs/readme.txt" destination="docs/" />
<file source="not/there.dll" destination="SKSE/Plugins/there.dll" />
</requiredInstallFiles></config>"#;
        let src = w.folder(
            "Placement",
            &[
                ("fomod/ModuleConfig.xml", xml.as_bytes()),
                ("data/meshes/x.nif", b"n"),
                ("loader/skse64_loader.exe", b"exe"),
                ("esp/Thing.esp", b"esp"),
                ("docs/readme.txt", b"hi"),
            ],
        );
        let r = install(&w, &src, "Placement", &[]).unwrap();
        assert!(w.mod_file("Placement", "Data/meshes/x.nif").is_file());
        assert!(w.mod_file("Placement", "skse64_loader.exe").is_file(), "a root marker stays at the game root");
        assert!(w.mod_file("Placement", "Data/Thing.esp").is_file(), "no Data/Data");
        assert!(w.mod_file("Placement", "Data/docs/readme.txt").is_file(), "a destination ending in / is a folder");
        assert_eq!(r.fomod.unwrap().missing, ["not/there.dll"]);
        assert_eq!(r.contents.plugins, ["Thing.esp"]);
    }

    #[test]
    fn an_unusable_installer_falls_back_to_the_archive_layout() {
        let w = world();
        let src = w.folder("Broken", &[("fomod/ModuleConfig.xml", b"<config"), ("meshes/a.nif", b"n")]);
        let r = install(&w, &src, "Broken", &[]).unwrap();
        assert!(r.fomod.is_none());
        assert!(r.warnings.iter().any(|m| m.contains("FOMOD installer was ignored")), "{:?}", r.warnings);
        assert!(w.mod_file("Broken", "Data/meshes/a.nif").is_file());
    }

    #[test]
    fn the_options_of_an_installer_can_be_read_without_installing() {
        let w = world();
        let src = builds_source(&w);
        let o = w.game.fomod_options(&src, &[]).unwrap().expect("has an installer");
        assert_eq!(o.steps[0].groups[0].options.len(), 3);
        assert!(o.chosen()[0].contains("1.6.1170"));
        assert!(w.game.mods().unwrap().is_empty(), "nothing was installed");
        let plain = w.folder("Plain2", &[("meshes/a.nif", b"n")]);
        assert!(w.game.fomod_options(&plain, &[]).unwrap().is_none());
    }

    #[test]
    fn the_installer_is_read_from_a_zip_without_unpacking_it() {
        let w = world();
        let zip_path = w.root.join("builds.zip");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        for (name, bytes) in [
            ("Wrapper/fomod/ModuleConfig.xml", BUILDS.as_bytes()),
            ("Wrapper/AE1170/SKSE/Plugins/po3.dll", b"ae1170".as_slice()),
            ("Wrapper/Required/Scripts/po3.pex", b"pex".as_slice()),
        ] {
            z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, bytes).unwrap();
        }
        z.finish().unwrap();
        let o = w.game.fomod_options(&zip_path, &[]).unwrap().expect("has an installer");
        assert!(o.chosen()[0].contains("1.6.1170"));
        // And the whole install works from the zip, through the wrapper folder.
        let r = install(&w, &zip_path, "FromZip", &[]).unwrap();
        assert_eq!(r.files, 2);
        // Reading the installer left no stray folders behind.
        assert!(crate::mods::list_names(&w.game.mods_dir()).unwrap().iter().all(|n| n == "FromZip"));
    }

    // ------------------------------------------------------------ archives after installing

    /// A zip at `path` holding `files`.
    fn zip_at(path: &Path, files: &[(&str, &[u8])]) -> PathBuf {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, bytes) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, bytes).unwrap();
        }
        z.finish().unwrap();
        path.to_path_buf()
    }

    fn from_nexus(name: &str) -> InstallOptions {
        InstallOptions {
            name: Some(name.into()),
            replace: true,
            meta: ModMeta {
                nexus: Some(NexusRef {
                    game: "skyrimspecialedition".into(),
                    mod_id: 1,
                    file_id: Some(2),
                    file_name: None,
                }),
                ..ModMeta::default()
            },
            ..InstallOptions::default()
        }
    }

    const PLAIN: &[(&str, &[u8])] = &[("meshes/a.nif", b"n")];

    #[test]
    fn a_nexus_download_is_deleted_once_installed() {
        let w = world();
        let archive = zip_at(&w.game.downloads_dir().join("a-1-2.zip"), PLAIN);
        let r = w.game.install_mod(&archive, &from_nexus("A")).unwrap();
        assert!(r.archive_removed && !archive.exists());
        assert!(w.mod_file("A", "Data/meshes/a.nif").is_file(), "the mod itself is installed");
        // Reinstalling knows where it came from, to download it again.
        assert_eq!(w.game.mod_meta("A").unwrap().source.as_deref(), Some(archive.display().to_string().as_str()));
    }

    #[test]
    fn a_program_that_refuses_the_game_folder_goes_to_tools() {
        let w = world();
        // DynDOLOD 3's archive: one folder with the program and its scripts.
        let src = w.folder(
            "DynDOLOD 3 Alpha",
            &[("DynDOLOD/DynDOLODx64.exe", b"exe"), ("DynDOLOD/Edit Scripts/a.pas", b"pas")],
        );
        let r = w.game.install_mod(&src, &InstallOptions::default()).unwrap();
        let dest = r.tool_dir.expect("installed as a program");
        assert_eq!(dest.parent(), Some(w.game.loom.home().join("tools").as_path()));
        assert!(dest.join("DynDOLODx64.exe").is_file() && dest.join("Edit Scripts/a.pas").is_file());
        assert!(w.game.mods().unwrap().is_empty(), "no mod was made");
        let spec = w.game.tool_spec("dyndolod").unwrap();
        assert_eq!(w.game.find_tool_exe(&spec), Some(dest.join("DynDOLODx64.exe")));
        // Next to game files it stays a mod: only the tool alone is moved.
        let mixed = w.folder("Mixed", &[("DynDOLOD/DynDOLODx64.exe", b"exe"), ("meshes/a.nif", b"n")]);
        let r = w.game.install_mod(&mixed, &InstallOptions::default()).unwrap();
        assert!(r.tool_dir.is_none() && w.mod_file("Mixed", "Data/meshes/a.nif").is_file());
    }

    #[test]
    fn archives_that_should_stay_are_kept() {
        let mut w = world();
        // The user's own archive, outside the downloads folder.
        let theirs = zip_at(&w.root.join("mine").join("a.zip"), PLAIN);
        assert!(!w.game.install_mod(&theirs, &from_nexus("Theirs")).unwrap().archive_removed);
        assert!(theirs.exists());
        // A download with no Nexus file to fetch again.
        let local = zip_at(&w.game.downloads_dir().join("local.zip"), PLAIN);
        let opts = InstallOptions { name: Some("Local".into()), ..InstallOptions::default() };
        assert!(!w.game.install_mod(&local, &opts).unwrap().archive_removed);
        assert!(local.exists());
        // A FOMOD whose answer was guessed: changing it reads the archive again.
        let guess = r#"<config><moduleName>Pick</moduleName><installSteps><installStep name="Main"><optionalFileGroups>
<group name="Color" type="SelectExactlyOne"><plugins>
<plugin name="Red"><files><folder source="red" destination="" /></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
<plugin name="Blue"><files><folder source="blue" destination="" /></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
</plugins></group></optionalFileGroups></installStep></installSteps></config>"#;
        let fomod = zip_at(
            &w.game.downloads_dir().join("pick-1-2.zip"),
            &[("fomod/ModuleConfig.xml", guess.as_bytes()), ("red/meshes/r.nif", b"r"), ("blue/meshes/b.nif", b"b")],
        );
        let r = w.game.install_mod(&fomod, &from_nexus("Pick")).unwrap();
        assert!(!r.fomod.unwrap().guessed.is_empty(), "the test needs a guessed answer");
        assert!(!r.archive_removed && fomod.exists());
        // Answered, it goes.
        let answered = InstallOptions { choices: vec!["Blue".into()], ..from_nexus("Pick") };
        assert!(w.game.install_mod(&fomod, &answered).unwrap().archive_removed);
        // And when the user asked to keep downloads, nothing goes.
        w.game.loom.config.keep_downloads = true;
        let kept = zip_at(&w.game.downloads_dir().join("b-1-2.zip"), PLAIN);
        assert!(!w.game.install_mod(&kept, &from_nexus("B")).unwrap().archive_removed);
        assert!(kept.exists());
    }

    #[test]
    fn disk_usage_counts_mods_downloads_and_overwrite() {
        let w = world();
        let archive = zip_at(&w.game.downloads_dir().join("kept.zip"), PLAIN);
        let opts = InstallOptions { name: Some("K".into()), ..InstallOptions::default() };
        w.game.install_mod(&archive, &opts).unwrap();
        std::fs::create_dir_all(w.game.overwrite_dir()).unwrap();
        std::fs::write(w.game.overwrite_dir().join("log.txt"), b"12345").unwrap();
        let u = w.game.disk_usage().unwrap();
        assert_eq!(u.mods, 1);
        assert_eq!((u.downloads, u.download_files), (std::fs::metadata(&archive).unwrap().len(), 1));
        assert_eq!(u.overwrite, 5);
    }

    #[test]
    fn mod_files_lists_and_filters() {
        let w = world();
        let src = w.folder(
            "Files",
            &[("meshes/a.nif", b"1"), ("meshes/b.nif", b"2"), ("textures/a.dds", b"3"), ("x.esp", b"4")],
        );
        install(&w, &src, "Files", &[]).unwrap();
        let all = w.game.mod_files("Files", None, 100).unwrap();
        assert_eq!(all.total, 4);
        let nif = w.game.mod_files("Files", Some("*.nif"), 100).unwrap();
        assert_eq!(nif.files, ["Data/meshes/a.nif", "Data/meshes/b.nif"]);
        let part = w.game.mod_files("Files", Some("TEXTURES"), 100).unwrap();
        assert_eq!(part.files, ["Data/textures/a.dds"]);
        let capped = w.game.mod_files("Files", None, 1).unwrap();
        assert_eq!((capped.total, capped.files.len()), (4, 1));
        assert!(w.game.mod_files("Nope", None, 1).is_err());
    }

    #[test]
    fn placement_in_the_layout() {
        let l = layout("Data", &["meshes"], &["skse64_*.dll", "enbseries"], Fallback::Data);
        assert_eq!(place_in_layout(&l, "meshes/a.nif"), "Data/meshes/a.nif");
        assert_eq!(place_in_layout(&l, "Data/meshes/a.nif"), "Data/meshes/a.nif");
        assert_eq!(place_in_layout(&l, "data"), "data");
        assert_eq!(place_in_layout(&l, "skse64_1_6_1179.dll"), "skse64_1_6_1179.dll");
        assert_eq!(place_in_layout(&l, "enbseries/x.fx"), "enbseries/x.fx");
        assert_eq!(place_in_layout(&l, "Database/x"), "Data/Database/x");
        let root = layout("", &["x"], &[], Fallback::Root);
        assert_eq!(place_in_layout(&root, "a/b"), "a/b");
    }
}
