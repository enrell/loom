//! [`Loom`]: the library on disk, and [`Game`]: one managed game.
//!
//! Every user-facing operation is a method here (or on [`Game`]); the CLI,
//! the MCP server and the desktop app are thin layers over these methods, so
//! a person and an agent always have the same powers.

use std::path::{Path, PathBuf};

use loom_plugin::GameSpec;
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::error::{Context, Error, Result};
use crate::fsx;
use crate::plugins::{Installed, Store};
use crate::profile::Profile;

/// `games/<id>/instance.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Instance {
    /// Game slug, as declared by its plugin.
    pub game: String,
    /// The game's install folder.
    pub path: PathBuf,
    /// Active profile.
    pub profile: String,
    /// Programs the user added to start inside the game's view.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub programs: Vec<Program>,
    /// Linux: the Proton folder to run the game with, instead of the one
    /// Steam uses for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proton: Option<PathBuf>,
    /// Linux: the Wine prefix (`.../pfx`), instead of Steam's
    /// `compatdata/<appid>/pfx`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<PathBuf>,
}

/// A program the user starts inside the game's virtual view (a tool or a
/// second launcher that no plugin knows about).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub id: String,
    pub name: String,
    /// Absolute path of the executable.
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
}

impl Instance {
    /// The game folder as this program sees it. A library shared with Windows
    /// holds Windows paths; inside WSL they are on a mounted drive.
    fn local(&self) -> Instance {
        let mut i = self.clone();
        if crate::wsl::inside() {
            i.path = crate::wsl::to_linux(&i.path);
            for p in &mut i.programs {
                p.path = crate::wsl::to_linux(&p.path);
            }
        }
        i
    }

    /// The game folder as it is stored: a Windows path when the library is
    /// shared with Windows.
    fn stored(&self) -> Instance {
        let mut i = self.clone();
        if crate::wsl::inside() {
            i.path = crate::wsl::to_windows(&i.path);
            for p in &mut i.programs {
                p.path = crate::wsl::to_windows(&p.path);
            }
        }
        i
    }
}

/// The Loom library.
#[derive(Debug, Clone)]
pub struct Loom {
    home: PathBuf,
    pub config: Config,
    pub plugins: Store,
}

impl Loom {
    /// Opens (creating if needed) the library at `home`.
    pub fn open(home: impl Into<PathBuf>) -> Result<Self> {
        let home = home.into();
        std::fs::create_dir_all(home.join("games")).ctx(|| format!("creating {}", home.display()))?;
        let mut config = Config::load(&home.join("config.toml"))?;
        if crate::wsl::inside() {
            config.openvfs_dir = config.openvfs_dir.map(|p| crate::wsl::to_linux(&p));
            config.tool_paths = config.tool_paths.iter().map(|p| crate::wsl::to_linux(p)).collect();
            config.catalog_dirs = config.catalog_dirs.iter().map(|p| crate::wsl::to_linux(p)).collect();
        }
        let plugins = Store::new(&home);
        Ok(Self { home, config, plugins })
    }

    /// Opens the default library ([`crate::paths::default_home`]).
    pub fn open_default() -> Result<Self> {
        Self::open(crate::paths::default_home())
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Where programs that must stay out of the game folder (`outside_game`
    /// tools) are installed. DynDOLOD also refuses any folder under the user
    /// profile, where the default library is, so on Windows the default
    /// library uses `C:\Loom\tools`; another library keeps its own `tools`.
    pub fn programs_dir(&self) -> PathBuf {
        let windows_root = || {
            let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
            PathBuf::from(format!("{drive}\\Loom\\tools"))
        };
        if self.home != crate::paths::default_home() {
            self.home.join("tools")
        } else if cfg!(windows) {
            windows_root()
        } else if crate::wsl::inside() {
            crate::wsl::to_linux(Path::new("C:\\Loom\\tools"))
        } else {
            self.home.join("tools")
        }
    }

    pub fn save_config(&self) -> Result<()> {
        let mut config = self.config.clone();
        if crate::wsl::inside() {
            config.openvfs_dir = config.openvfs_dir.map(|p| crate::wsl::to_windows(&p));
            config.tool_paths = config.tool_paths.iter().map(|p| crate::wsl::to_windows(p)).collect();
            config.catalog_dirs = config.catalog_dirs.iter().map(|p| crate::wsl::to_windows(p)).collect();
        }
        config.save(&self.home.join("config.toml"))
    }

    fn game_dir(&self, id: &str) -> PathBuf {
        self.home.join("games").join(id)
    }

    /// Games that have been set up, whether or not their plugin is installed.
    pub fn game_ids(&self) -> Result<Vec<String>> {
        let dir = self.home.join("games");
        let mut ids = Vec::new();
        for e in std::fs::read_dir(&dir).ctx(|| format!("reading {}", dir.display()))? {
            let e = e.ctx(|| format!("reading {}", dir.display()))?;
            if e.path().join("instance.toml").is_file() {
                ids.push(e.file_name().to_string_lossy().into_owned());
            }
        }
        ids.sort();
        Ok(ids)
    }

    /// Opens a set-up game. Fails with [`Error::NoPlugin`] when its plugin was
    /// removed — the game's data stays intact until the plugin comes back.
    pub fn game(&self, id: &str) -> Result<Game> {
        let dir = self.game_dir(id);
        let path = dir.join("instance.toml");
        let text = std::fs::read_to_string(&path).map_err(|_| Error::UnknownGame(id.into()))?;
        let instance: Instance =
            toml::from_str(&text).map_err(|e| Error::BadFile { path: path.clone(), message: e.to_string() })?;
        let plugin = self.plugins.for_game(id)?;
        Ok(Game { dir, instance: instance.local(), plugin, loom: self.clone() })
    }

    /// Sets up a game from an installed plugin. Without `path`, the game is
    /// detected; with several installs found the first wins.
    pub fn add_game(&self, id: &str, path: Option<&Path>) -> Result<Game> {
        let plugin = self.plugins.for_game(id)?;
        let spec = plugin.manifest.game.as_ref().expect("game plugin");
        let path =
            match path {
                Some(p) => {
                    let p = std::path::absolute(p).ctx(|| format!("resolving {}", p.display()))?;
                    if !crate::detect::is_install(spec, &p) {
                        return Err(Error::invalid(format!(
                            "{} does not look like {} (missing {})",
                            p.display(),
                            spec.name,
                            missing_requirement(spec, &p)
                        )));
                    }
                    p
                }
                None => crate::detect::find(spec).into_iter().next().map(|c| c.path).ok_or_else(|| {
                    Error::invalid(format!("{} was not found; pass its folder with --path", spec.name))
                })?,
            };
        let dir = self.game_dir(id);
        let instance_path = dir.join("instance.toml");
        if instance_path.exists() {
            return Err(Error::invalid(format!("{id} is already set up at {}", dir.display())));
        }
        for sub in ["mods", "downloads", "profiles"] {
            std::fs::create_dir_all(dir.join(sub)).ctx(|| format!("creating {}", dir.display()))?;
        }
        let instance = Instance {
            game: id.into(),
            path,
            profile: "default".into(),
            programs: Vec::new(),
            proton: None,
            prefix: None,
        };
        write_toml(&instance_path, &instance.stored())?;
        let game = Game { dir, instance, plugin, loom: self.clone() };
        if !game.profile_dir("default").exists() {
            Profile::default().save(&game.profile_dir("default"))?;
        }
        Ok(game)
    }

    /// Points a set-up game at a different install folder (moved game).
    pub fn set_game_path(&self, id: &str, path: &Path) -> Result<()> {
        let game = self.game(id)?;
        let path = std::path::absolute(path).ctx(|| format!("resolving {}", path.display()))?;
        if !crate::detect::is_install(game.spec(), &path) {
            return Err(Error::invalid(format!("{} does not look like {}", path.display(), game.spec().name)));
        }
        let mut instance = game.instance.clone();
        instance.path = path;
        // `game()` handed back the path this process sees. Store the Windows
        // form when the library is shared, same as `add_game`.
        write_toml(&self.game_dir(id).join("instance.toml"), &instance.stored())
    }

    /// Forgets a game. Mods and profiles are deleted only with `purge`.
    pub fn remove_game(&self, id: &str, purge: bool) -> Result<()> {
        let dir = self.game_dir(id);
        if !dir.join("instance.toml").exists() {
            return Err(Error::UnknownGame(id.into()));
        }
        if purge {
            std::fs::remove_dir_all(&dir).ctx(|| format!("removing {}", dir.display()))
        } else {
            std::fs::remove_file(dir.join("instance.toml")).ctx(|| format!("removing {}", dir.display()))
        }
    }

    /// Game plugins installed, with whether each game is found on this PC.
    pub fn available_games(&self) -> Result<Vec<AvailableGame>> {
        let set_up = self.game_ids()?;
        let mut out = Vec::new();
        for p in self.plugins.list()? {
            let Some(g) = &p.manifest.game else { continue };
            out.push(AvailableGame {
                id: g.id.clone(),
                name: g.name.clone(),
                plugin: p.lock.id.clone(),
                set_up: set_up.contains(&g.id),
                found: crate::detect::find(g),
            });
        }
        Ok(out)
    }
}

/// A game plugin and where its game was found.
#[derive(Debug, Clone, Serialize)]
pub struct AvailableGame {
    pub id: String,
    pub name: String,
    pub plugin: String,
    pub set_up: bool,
    pub found: Vec<crate::detect::Candidate>,
}

fn missing_requirement(spec: &GameSpec, dir: &Path) -> String {
    spec.detect
        .requires
        .iter()
        .find(|f| !crate::paths::join_rel(dir, f).exists())
        .cloned()
        .or_else(|| spec.executables.iter().find(|e| e.default).map(|e| e.path.clone()))
        .unwrap_or_default()
}

/// Linux itself, not Windows and not a WSL distribution sharing the Windows
/// library: games run under Proton here.
pub fn native_linux() -> bool {
    cfg!(target_os = "linux") && !crate::wsl::inside()
}

pub(crate) fn write_toml<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let text = toml::to_string_pretty(value).expect("serializable");
    fsx::write_atomic(path, text.as_bytes()).ctx(|| format!("writing {}", path.display()))
}

pub(crate) fn read_toml<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let text = std::fs::read_to_string(path).ctx(|| format!("reading {}", path.display()))?;
    toml::from_str(&text).map_err(|e| Error::BadFile { path: path.into(), message: e.to_string() })
}

/// One managed game: its folder in the library, its install, its plugin.
#[derive(Debug, Clone)]
pub struct Game {
    dir: PathBuf,
    pub instance: Instance,
    pub plugin: Installed,
    pub(crate) loom: Loom,
}

impl Game {
    pub fn id(&self) -> &str {
        &self.instance.game
    }

    pub fn spec(&self) -> &GameSpec {
        self.plugin.manifest.game.as_ref().expect("game plugin")
    }

    /// The game's real install folder.
    pub fn root(&self) -> &Path {
        &self.instance.path
    }

    /// Linux: how this Windows game runs under Proton (its prefix, the
    /// Proton and runtime Steam uses). `None` on Windows, inside WSL, and
    /// for games that aren't Windows programs in a Steam library.
    pub fn compat(&self) -> Option<crate::proton::Compat> {
        if !native_linux() {
            return None;
        }
        let exe = self.spec().executables.iter().find(|e| e.default).or_else(|| self.spec().executables.first())?;
        if !crate::proton::is_windows_program(Path::new(&exe.path)) {
            return None;
        }
        let overrides =
            crate::proton::Overrides { proton: self.instance.proton.clone(), prefix: self.instance.prefix.clone() };
        crate::proton::for_game(self.root(), &self.spec().detect.steam, &overrides)
    }

    /// Expands a plugin path template for this game: `{game}` is its folder,
    /// and the Windows user folders are its Proton prefix's on Linux.
    pub fn expand_path(&self, template: &str) -> Result<PathBuf> {
        let prefix = self.compat().map(|c| c.prefix());
        crate::paths::expand_in(template, Some(self.root()), prefix.as_deref())
    }

    /// [`Self::expand_path`] with `*` / `?` matched against the folders.
    pub fn expand_glob_path(&self, template: &str) -> Result<Vec<PathBuf>> {
        let prefix = self.compat().map(|c| c.prefix());
        crate::paths::expand_glob_in(template, Some(self.root()), prefix.as_deref())
    }

    /// `path` as the game's programs see it: through Wine's drives for a
    /// Proton game, as it is everywhere else.
    pub fn guest_path(&self, path: &Path) -> String {
        match self.compat() {
            Some(c) => c.guest_path(path),
            None => path.display().to_string(),
        }
    }

    pub fn library_dir(&self) -> &Path {
        &self.dir
    }

    pub fn mods_dir(&self) -> PathBuf {
        self.dir.join("mods")
    }

    pub fn downloads_dir(&self) -> PathBuf {
        self.dir.join("downloads")
    }

    pub fn profile_dir(&self, name: &str) -> PathBuf {
        self.dir.join("profiles").join(name)
    }

    pub fn active_profile(&self) -> &str {
        &self.instance.profile
    }

    pub fn profile(&self) -> Result<Profile> {
        Profile::load(&self.profile_dir(&self.instance.profile))
    }

    pub fn save_profile(&self, profile: &Profile) -> Result<()> {
        profile.save(&self.profile_dir(&self.instance.profile))
    }

    pub fn overwrite_dir(&self) -> PathBuf {
        self.profile_dir(&self.instance.profile).join("overwrite")
    }

    pub fn profiles(&self) -> Result<Vec<String>> {
        let dir = self.dir.join("profiles");
        let mut out = Vec::new();
        for e in std::fs::read_dir(&dir).ctx(|| format!("reading {}", dir.display()))? {
            let e = e.ctx(|| format!("reading {}", dir.display()))?;
            if e.path().join(crate::profile::PROFILE_FILE).is_file() {
                out.push(e.file_name().to_string_lossy().into_owned());
            }
        }
        out.sort();
        Ok(out)
    }

    /// Creates a profile, empty or as a copy of `from` (mods, load order and
    /// overwrite included).
    pub fn create_profile(&self, name: &str, from: Option<&str>) -> Result<()> {
        if !crate::paths::is_safe_name(name) {
            return Err(Error::invalid(format!("{name:?} is not a valid profile name")));
        }
        let dest = self.profile_dir(name);
        if dest.exists() {
            return Err(Error::invalid(format!("profile {name:?} already exists")));
        }
        if let Some(src) = from {
            let src = self.profile_dir(src);
            if !src.join(crate::profile::PROFILE_FILE).exists() {
                return Err(Error::UnknownProfile(from.unwrap_or_default().into()));
            }
            fsx::copy_tree(&src, &dest).ctx(|| format!("copying profile to {}", dest.display()))?;
            Ok(())
        } else {
            let mut p = Profile::default();
            // A new profile knows every installed mod, all disabled.
            for m in crate::mods::list_names(&self.mods_dir())? {
                p.mods.push(crate::profile::ModRef { name: m, enabled: false });
            }
            p.save(&dest)
        }
    }

    pub fn switch_profile(&mut self, name: &str) -> Result<()> {
        if !self.profile_dir(name).join(crate::profile::PROFILE_FILE).exists() {
            return Err(Error::UnknownProfile(name.into()));
        }
        self.instance.profile = name.into();
        self.save_instance()
    }

    fn save_instance(&self) -> Result<()> {
        write_toml(&self.dir.join("instance.toml"), &self.instance.stored())
    }

    /// The programs added to start in this game's view.
    pub fn programs(&self) -> &[Program] {
        &self.instance.programs
    }

    /// Adds a program to start in the game's view. The id comes from the name.
    pub fn add_program(&mut self, name: &str, path: &Path, args: Vec<String>) -> Result<Program> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::invalid("a program needs a name"));
        }
        let path = std::path::absolute(path).ctx(|| format!("resolving {}", path.display()))?;
        if !path.is_file() {
            return Err(Error::invalid(format!("{} is not a file", path.display())));
        }
        let slug: String =
            name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
        let mut id = format!("prog-{}", slug.trim_matches('-'));
        let mut n = 2;
        while self.instance.programs.iter().any(|p| p.id == id) || self.spec().executables.iter().any(|e| e.id == id) {
            id = format!("prog-{}-{n}", slug.trim_matches('-'));
            n += 1;
        }
        let program = Program { id, name: name.into(), path, args };
        self.instance.programs.push(program.clone());
        self.save_instance()?;
        Ok(program)
    }

    pub fn remove_program(&mut self, id: &str) -> Result<()> {
        let before = self.instance.programs.len();
        self.instance.programs.retain(|p| p.id != id);
        if self.instance.programs.len() == before {
            return Err(Error::invalid(format!("no program {id:?}")));
        }
        self.save_instance()
    }

    pub fn remove_profile(&self, name: &str) -> Result<()> {
        if name == self.instance.profile {
            return Err(Error::invalid("cannot remove the active profile; switch first"));
        }
        let dir = self.profile_dir(name);
        if !dir.exists() {
            return Err(Error::UnknownProfile(name.into()));
        }
        std::fs::remove_dir_all(&dir).ctx(|| format!("removing {}", dir.display()))
    }

    /// Applies `f` to every profile (used when mods are added or removed).
    pub(crate) fn for_each_profile(&self, mut f: impl FnMut(&str, &mut Profile)) -> Result<()> {
        for name in self.profiles()? {
            let dir = self.profile_dir(&name);
            let mut p = Profile::load(&dir)?;
            f(&name, &mut p);
            p.save(&dir)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::testutil::world;

    #[test]
    fn programs_are_kept_with_the_game_and_can_be_removed() {
        let mut w = world();
        let exe = w.folder("loot", &[("LOOT.exe", b"MZ")]).join("LOOT.exe");
        let p = w.game.add_program("LOOT", &exe, vec!["--auto-sort".into()]).unwrap();
        assert_eq!(p.id, "prog-loot");
        assert_eq!(w.game.add_program("LOOT", &exe, vec![]).unwrap().id, "prog-loot-2");

        // A fresh handle reads them back from instance.toml.
        let again = w.game.loom.game("testgame").unwrap();
        assert_eq!(again.programs().len(), 2);
        assert_eq!(again.programs()[0].args, ["--auto-sort"]);
        assert_eq!(again.programs()[0].path, exe);

        w.game.remove_program("prog-loot").unwrap();
        assert_eq!(w.game.loom.game("testgame").unwrap().programs().len(), 1);
        assert!(w.game.remove_program("prog-loot").is_err());
    }

    #[test]
    fn a_program_must_be_a_file_with_a_name() {
        let mut w = world();
        let exe = w.folder("x", &[("a.exe", b"MZ")]).join("a.exe");
        assert!(w.game.add_program("  ", &exe, vec![]).is_err());
        assert!(w.game.add_program("Missing", &w.root.join("nope.exe"), vec![]).is_err());
    }
}
