//! Scene shortcuts: start a game at a point its own build already has (a
//! chapter, a scene, a gallery), chosen from a catalog kept outside Loom.
//!
//! A catalog (`<game id>.json` in one of the `catalog_dirs`; the format is in
//! `docs/SCENES.md`) indexes a game's scenes and names a few shortcuts.
//! Applying one writes the small file the game's engine needs into the
//! `Generated - Scenes` mod. The virtual file system projects it into the game
//! like any other mod: it shows in the mod list, is enabled in the active
//! profile, and disabling or removing the mod undoes it. The game folder is
//! never written.
//!
//! Engines are adapters, picked by the catalog's `engine`. An adapter knows
//! which files make its engine start at an entry point; the catalog only says
//! which entry point, and which values to set first.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{Context, Error, Result};
use crate::library::Game;

/// The catalog format this Loom reads.
pub const CATALOG_FORMAT: u32 = 1;

/// The mod a shortcut is written to is `Generated - Scenes`.
const MOD_TOOL: &str = "Scenes";
/// `generated_by` of that mod.
const GENERATED_BY: &str = "scenes";
/// The first line of an adapter's main file names the entry it holds.
const MARKER: &str = "loom-scene:";

/// A game's scene catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub format: u32,
    /// The Loom game id it describes (the file is `<game>.json`).
    pub game: String,
    /// The engine adapter that applies its entries (`renpy`). A catalog for
    /// another engine can be listed but not applied.
    pub engine: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Values set before every jump; an entry's own `state` wins.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub state: Map<String, Value>,
    #[serde(default)]
    pub scenes: Vec<Entry>,
    #[serde(default)]
    pub shortcuts: Vec<Entry>,
}

/// A scene of the index or a named shortcut: a point the game can start at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// Unique in the catalog, scenes and shortcuts together.
    pub id: String,
    pub title: String,
    /// Where the engine enters it (a Ren'Py label). Shortcuts need one; a
    /// scene without one is listed but can't be applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Values set right before the jump (`persistent.flag`, `day`, …).
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub state: Map<String, Value>,
    /// What the game checks before it, as the catalog's author wrote it.
    /// Shown, never evaluated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<String>,
    /// What it changes, as written. Shown, never evaluated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sets: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<Confidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// How sure the catalog is that the entry point exists in the build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    /// Seen in the game's files.
    Observed,
    /// Deduced (from a name or a pattern); may not exist in this build.
    Inferred,
    Unknown,
}

impl Catalog {
    /// Reads and checks a catalog file.
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).ctx(|| format!("reading {}", path.display()))?;
        let bad = |message: String| Error::BadFile { path: path.into(), message };
        let catalog: Self = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
        catalog.validate().map_err(|problems| bad(problems.join("; ")))?;
        Ok(catalog)
    }

    /// Everything the schema alone doesn't check. Returns all problems.
    pub fn validate(&self) -> std::result::Result<(), Vec<String>> {
        let mut p = Vec::new();
        if self.format != CATALOG_FORMAT {
            p.push(format!("format = {} is not supported (this Loom reads format {CATALOG_FORMAT})", self.format));
        }
        if !loom_plugin::is_slug(&self.game) {
            p.push(format!("game {:?} must be a Loom game id", self.game));
        }
        if !loom_plugin::is_slug(&self.engine) {
            p.push(format!("engine {:?} must be a lowercase slug, like renpy", self.engine));
        }
        let mut ids = BTreeSet::new();
        for (kind, e) in self.entries() {
            if !is_entry_id(&e.id) {
                p.push(format!("{kind} {:?}: an id is 1 to 64 letters, digits, '-', '_' or '.'", e.id));
            }
            if !ids.insert(e.id.as_str()) {
                p.push(format!("{kind} {:?}: duplicate id", e.id));
            }
            if e.title.trim().is_empty() {
                p.push(format!("{kind} {:?}: title is empty", e.id));
            }
            if e.label.as_deref().is_some_and(|l| l.trim().is_empty()) {
                p.push(format!("{kind} {:?}: label is empty", e.id));
            }
            if kind == "shortcut" && e.label.is_none() {
                p.push(format!("shortcut {:?} needs a label", e.id));
            }
        }
        if p.is_empty() { Ok(()) } else { Err(p) }
    }

    /// Shortcuts first, then scenes.
    fn entries(&self) -> impl Iterator<Item = (&'static str, &Entry)> {
        self.shortcuts.iter().map(|e| ("shortcut", e)).chain(self.scenes.iter().map(|e| ("scene", e)))
    }

    /// The shortcut or scene with this id.
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries().find(|(_, e)| e.id == id).map(|(_, e)| e)
    }
}

fn is_entry_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// What [`Game::scenes`] reports.
#[derive(Debug, Clone, Serialize)]
pub struct SceneList {
    pub game: String,
    pub catalog: PathBuf,
    pub engine: String,
    /// Loom has an adapter for the engine: entries with a label can be applied.
    pub can_apply: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What the `Generated - Scenes` mod holds now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied: Option<AppliedScene>,
    pub shortcuts: Vec<Entry>,
    pub scenes: Vec<Entry>,
    /// Entries the tag filter left out.
    #[serde(skip_serializing_if = "is_zero")]
    pub filtered_out: usize,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde's skip_serializing_if passes a reference
fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// The entry a `Generated - Scenes` mod holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppliedScene {
    pub id: String,
    pub output_mod: String,
    /// Enabled in the active profile: the next start uses it.
    pub enabled: bool,
}

/// What [`Game::apply_scene`] did.
#[derive(Debug, Clone, Serialize)]
pub struct SceneApplied {
    pub id: String,
    pub title: String,
    pub label: String,
    /// The mod that holds the shortcut, enabled in the active profile.
    pub output_mod: String,
    /// Its files, relative to the game root.
    pub files: Vec<String>,
    /// Values set before the jump (the catalog's, then the entry's).
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub state: Map<String, Value>,
    /// What the engine compiled from an earlier shortcut, deleted from the
    /// profiles' overwrite folders.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<PathBuf>,
    /// What to do in the game.
    pub next: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// What [`Game::clear_scene`] did.
#[derive(Debug, Clone, Serialize)]
pub struct SceneCleared {
    /// The mod that was removed (none when there was no shortcut).
    pub output_mod: Option<String>,
    pub removed: Vec<PathBuf>,
}

/// Files to write: path relative to the game root, content.
type Files = Vec<(String, String)>;

/// How one engine starts a game at an entry point.
struct Adapter {
    engine: &'static str,
    /// The file (relative to the game root) whose first line carries [`MARKER`].
    main: &'static str,
    /// Fails, saying why, when the install doesn't look like this engine.
    check: fn(&Path) -> Result<()>,
    /// The files that make a new game start at `jump.label` after setting
    /// `jump.state`; `main` first.
    files: fn(&Jump) -> Result<Files>,
    /// Files the engine derives from those while it runs (in the overwrite
    /// folder); they go when the shortcut is replaced or cleared.
    derived: &'static [&'static str],
    /// What the user does in the game afterwards.
    next: &'static str,
}

/// What an adapter is asked to write.
struct Jump<'a> {
    id: &'a str,
    title: &'a str,
    label: &'a str,
    state: &'a Map<String, Value>,
}

const ADAPTERS: &[Adapter] = &[Adapter {
    engine: "renpy",
    main: renpy::FILE,
    check: renpy::check,
    files: renpy::files,
    derived: renpy::DERIVED,
    next: renpy::NEXT,
}];

fn adapter(engine: &str) -> Option<&'static Adapter> {
    ADAPTERS.iter().find(|a| a.engine == engine)
}

/// The engines Loom can apply entries for.
pub fn supported_engines() -> Vec<&'static str> {
    ADAPTERS.iter().map(|a| a.engine).collect()
}

impl Game {
    /// This game's catalog: `<game id>.json` in the first of the configured
    /// `catalog_dirs` that has one.
    pub fn scene_catalog(&self) -> Result<(PathBuf, Catalog)> {
        let file = format!("{}.json", self.id());
        let dirs = &self.loom.config.catalog_dirs;
        let path = dirs.iter().map(|d| d.join(&file)).find(|p| p.is_file()).ok_or_else(|| {
            Error::invalid(if dirs.is_empty() {
                format!(
                    "no scene catalog folder is set: put {file} in a folder and run `loom config set catalog_dirs <folder>`"
                )
            } else {
                format!("no scene catalog for {}: none of the catalog_dirs has {file}", self.id())
            })
        })?;
        let catalog = Catalog::load(&path)?;
        if catalog.game != self.id() {
            return Err(Error::BadFile {
                path,
                message: format!("it describes game {:?}, not {:?}", catalog.game, self.id()),
            });
        }
        Ok((path, catalog))
    }

    /// The catalog's shortcuts and scenes (only those tagged `tag`, when
    /// given) and the one applied now.
    pub fn scenes(&self, tag: Option<&str>) -> Result<SceneList> {
        let (path, catalog) = self.scene_catalog()?;
        let tag = tag.map(str::trim).filter(|t| !t.is_empty());
        let keep = |e: &Entry| tag.is_none_or(|t| e.tags.iter().any(|x| x.eq_ignore_ascii_case(t)));
        let total = catalog.shortcuts.len() + catalog.scenes.len();
        let shortcuts: Vec<Entry> = catalog.shortcuts.into_iter().filter(keep).collect();
        let scenes: Vec<Entry> = catalog.scenes.into_iter().filter(keep).collect();
        let adapter = adapter(&catalog.engine);
        Ok(SceneList {
            game: self.id().to_owned(),
            catalog: path,
            can_apply: adapter.is_some(),
            applied: adapter.and_then(|a| self.applied_scene(a)),
            filtered_out: total - shortcuts.len() - scenes.len(),
            engine: catalog.engine,
            title: catalog.title,
            shortcuts,
            scenes,
        })
    }

    fn applied_scene(&self, adapter: &Adapter) -> Option<AppliedScene> {
        let name = crate::tools::generated_name(MOD_TOOL);
        let file = crate::paths::join_rel(&self.mods_dir().join(&name), adapter.main);
        let text = std::fs::read_to_string(file).ok()?;
        let id = text.lines().next()?.split_once(MARKER)?.1.split_whitespace().next()?.to_owned();
        let enabled = self.profile().ok()?.enabled().any(|m| m == name);
        Some(AppliedScene { id, output_mod: name, enabled })
    }

    /// Makes a new game start at the shortcut or scene `id`: its engine's
    /// files replace the content of the `Generated - Scenes` mod, which is
    /// enabled in the active profile. Disabling that mod undoes it.
    pub fn apply_scene(&self, id: &str) -> Result<SceneApplied> {
        let (_, catalog) = self.scene_catalog()?;
        let entry = catalog.entry(id).ok_or_else(|| {
            Error::invalid(format!("the catalog has no shortcut or scene {id:?}; see `loom scenes list {}`", self.id()))
        })?;
        let adapter = adapter(&catalog.engine).ok_or_else(|| {
            Error::invalid(format!(
                "Loom can't start {} games at a scene yet (it can: {})",
                catalog.engine,
                supported_engines().join(", ")
            ))
        })?;
        let label = entry.label.as_deref().ok_or_else(|| Error::invalid(format!("{id:?} has no label to start at")))?;
        (adapter.check)(self.root())?;
        let mut state = catalog.state.clone();
        state.extend(entry.state.clone());
        let files = (adapter.files)(&Jump { id, title: &entry.title, label, state: &state })?;

        let name = crate::tools::generated_name(MOD_TOOL);
        self.ensure_generated_mod(&name, GENERATED_BY)?;
        let dir = self.mods_dir().join(&name);
        // The mod holds one shortcut: the previous one's files go.
        for e in std::fs::read_dir(&dir).ctx(|| format!("reading {}", dir.display()))?.flatten() {
            let p = e.path();
            let gone = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
            gone.ctx(|| format!("clearing {}", p.display()))?;
        }
        for (rel, text) in &files {
            let p = crate::paths::join_rel(&dir, rel);
            crate::fsx::write_atomic(&p, text.as_bytes()).ctx(|| format!("writing {}", p.display()))?;
        }
        self.set_mod_enabled(&name, true)?;
        let removed = self.remove_derived(adapter)?;

        let mut warnings = Vec::new();
        if entry.confidence == Some(Confidence::Inferred) {
            warnings.push(format!(
                "the catalog only infers that label {label} exists; if the game says it doesn't, the catalog is wrong"
            ));
        }
        Ok(SceneApplied {
            id: id.to_owned(),
            title: entry.title.clone(),
            label: label.to_owned(),
            output_mod: name,
            files: files.into_iter().map(|(rel, _)| rel).collect(),
            state,
            removed,
            next: adapter.next.to_owned(),
            warnings,
        })
    }

    /// Removes the `Generated - Scenes` mod and what the engine compiled from
    /// it: the game starts as it always does.
    pub fn clear_scene(&self) -> Result<SceneCleared> {
        let name = crate::tools::generated_name(MOD_TOOL);
        let had = self.mods_dir().join(&name).is_dir();
        if had {
            self.remove_mod(&name)?;
        }
        let mut removed = Vec::new();
        for a in ADAPTERS {
            removed.extend(self.remove_derived(a)?);
        }
        Ok(SceneCleared { output_mod: had.then_some(name), removed })
    }

    /// Deletes the adapter's derived files from every profile's overwrite folder.
    fn remove_derived(&self, adapter: &Adapter) -> Result<Vec<PathBuf>> {
        let mut removed = Vec::new();
        for p in self.profiles()? {
            let overwrite = self.profile_dir(&p).join("overwrite");
            for rel in adapter.derived {
                let f = crate::paths::join_rel(&overwrite, rel);
                if f.is_file() {
                    std::fs::remove_file(&f).ctx(|| format!("removing {}", f.display()))?;
                    removed.push(f);
                }
            }
        }
        Ok(removed)
    }
}

/// Ren'Py: a script file in `game/` sends the main menu's "Start" to the
/// entry's label (through `config.label_overrides`), after setting the state.
mod renpy {
    use std::fmt::Write as _;
    use std::path::Path;

    use serde_json::Value;

    use super::{Files, Jump, MARKER};
    use crate::error::{Error, Result};

    pub(super) const FILE: &str = "game/loom_scene_jump.rpy";
    pub(super) const DERIVED: &[&str] = &["game/loom_scene_jump.rpyc"];
    pub(super) const NEXT: &str =
        "Start a new game from the main menu: it opens at the scene. Loading a save is not affected.";

    pub(super) fn check(root: &Path) -> Result<()> {
        if root.join("game").is_dir() {
            Ok(())
        } else {
            Err(Error::invalid(format!(
                "{} has no game folder, so it is not a Ren'Py game; check the catalog's engine",
                root.display()
            )))
        }
    }

    pub(super) fn files(j: &Jump) -> Result<Files> {
        if !is_label(j.label) {
            return Err(Error::invalid(format!("{:?} is not a Ren'Py label name", j.label)));
        }
        // `start` is the label that is redirected: jumping to it would loop.
        if j.label == "start" {
            return Err(Error::invalid("label start is where a new game begins anyway; there is nothing to skip to"));
        }
        let mut sets = Vec::new();
        for (key, value) in j.state {
            if !is_store_path(key) {
                return Err(Error::invalid(format!(
                    "state key {key:?} must be a variable name, or a dotted path like persistent.flag"
                )));
            }
            sets.push(format!("        loom_scene_set({}, {})\n", py_str(key), py_literal(value)));
        }
        let title: String = j.title.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let script = FILE.rsplit('/').next().unwrap_or(FILE);
        let mut text = format!(
            "# {MARKER} {id}\n\
             # Generated by Loom from a scene catalog: {title}\n\
             # It lives in the mod \"Generated - Scenes\". Disable or remove that mod\n\
             # (or run `loom scenes clear`) to start the game normally again.\n\
             \n\
             init 999 python:\n\
             \x20   # A compiled copy of this file can stay in the overwrite folder after\n\
             \x20   # the mod is disabled: act only while this file is part of the game.\n\
             \x20   import os\n\
             \x20   if os.path.isfile(os.path.join(config.gamedir, \"{script}\")):\n\
             \x20       config.label_overrides[\"start\"] = \"loom_scene_jump\"\n\
             \n\
             \x20   def loom_scene_set(path, value):\n\
             \x20       names = path.split(\".\")\n\
             \x20       target = store\n\
             \x20       for name in names[:-1]:\n\
             \x20           target = getattr(target, name)\n\
             \x20       setattr(target, names[-1], value)\n\
             \n\
             label loom_scene_jump:\n",
            id = j.id,
        );
        if !sets.is_empty() {
            text.push_str("    python:\n");
            text.extend(sets);
        }
        let _ = writeln!(text, "    jump {}", j.label);
        Ok(vec![(FILE.to_owned(), text)])
    }

    fn is_identifier(s: &str) -> bool {
        let mut chars = s.chars();
        chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    }

    /// `name` or `global.local`.
    fn is_label(s: &str) -> bool {
        let parts: Vec<&str> = s.split('.').collect();
        parts.len() <= 2 && parts.iter().all(|p| is_identifier(p))
    }

    /// `name` or `a.b.c`, without dunder names.
    fn is_store_path(s: &str) -> bool {
        s.split('.').all(|p| is_identifier(p) && !p.starts_with("__"))
    }

    /// A Python string literal (valid in Python 2 and 3).
    pub(super) fn py_str(s: &str) -> String {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('"');
        for c in s.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                // `\xNN` reads the same in Python 2 and 3 string literals.
                c if u32::from(c) < 0x100 && c.is_control() => {
                    let _ = write!(out, "\\x{:02x}", u32::from(c));
                }
                c if c.is_control() || c == '\u{2028}' || c == '\u{2029}' => {
                    let _ = write!(out, "\\u{:04x}", u32::from(c));
                }
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }

    /// The Python literal for a JSON value.
    pub(super) fn py_literal(v: &Value) -> String {
        match v {
            Value::Null => "None".into(),
            Value::Bool(b) => (if *b { "True" } else { "False" }).into(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => py_str(s),
            Value::Array(a) => format!("[{}]", a.iter().map(py_literal).collect::<Vec<_>>().join(", ")),
            Value::Object(o) => format!(
                "{{{}}}",
                o.iter().map(|(k, v)| format!("{}: {}", py_str(k), py_literal(v))).collect::<Vec<_>>().join(", ")
            ),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn names() {
            assert!(is_label("chapter_2") && is_label("ch2.part_b") && is_label("_hidden"));
            assert!(!is_label("2nd") && !is_label("a b") && !is_label("a.b.c") && !is_label("x\njump y"));
            assert!(!is_label("") && !is_label("café"));
            assert!(is_store_path("day") && is_store_path("persistent.route_a") && is_store_path("a.b.c"));
            assert!(!is_store_path("a;b") && !is_store_path("a..b") && !is_store_path("__class__"));
        }

        #[test]
        fn python_literals() {
            assert_eq!(py_literal(&serde_json::json!(null)), "None");
            assert_eq!(py_literal(&serde_json::json!([true, false, 3, 1.5])), "[True, False, 3, 1.5]");
            assert_eq!(py_literal(&serde_json::json!({ "a": { "b": "x" } })), r#"{"a": {"b": "x"}}"#);
            assert_eq!(py_str("say \"hi\"\n\\ end"), r#""say \"hi\"\n\\ end""#);
            assert_eq!(py_str("tab\there\u{1}"), r#""tab\there\x01""#);
            assert_eq!(py_str("ação"), "\"ação\"");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::World;

    const CATALOG: &str = r#"{
      "format": 1,
      "game": "testgame",
      "engine": "renpy",
      "title": "Test Game",
      "state": { "speed": 0 },
      "shortcuts": [
        { "id": "late", "title": "Late chapter with every route open", "label": "chapter3",
          "state": { "persistent.route_a": 10, "items": { "key": true } } }
      ],
      "scenes": [
        { "id": "s1", "title": "Chapter two opening", "label": "chapter2", "tags": ["chapter-2"],
          "requires": ["persistent.route_a > 9"], "confidence": "observed" },
        { "id": "s2", "title": "A guess", "label": "maybe_scene", "tags": ["Chapter-2", "extra"],
          "confidence": "inferred" },
        { "id": "s3", "title": "Only an index entry" }
      ]
    }"#;

    /// The test world with a Ren'Py-like `game/` folder and a catalog for it.
    fn world() -> World {
        world_with(CATALOG)
    }

    fn world_with(catalog: &str) -> World {
        let mut w = crate::testutil::world();
        let game = w.game.root().join("game");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("script.rpy"), "label start:\n    return\nlabel chapter2:\n    return\n").unwrap();
        let dir = w.root.join("catalogs");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("testgame.json"), catalog).unwrap();
        w.game.loom.config.catalog_dirs = vec![w.root.join("elsewhere"), dir];
        w
    }

    fn jump_file(w: &World) -> PathBuf {
        w.mod_file("Generated - Scenes", "game/loom_scene_jump.rpy")
    }

    #[test]
    fn a_catalog_is_read_and_checked() {
        let w = world();
        let (path, c) = w.game.scene_catalog().unwrap();
        assert!(path.ends_with("catalogs/testgame.json"));
        assert_eq!((c.scenes.len(), c.shortcuts.len()), (3, 1));
        assert_eq!(c.entry("s2").unwrap().confidence, Some(Confidence::Inferred));

        let mut bad = c.clone();
        bad.format = 2;
        bad.scenes[1].id = "s1".into();
        bad.shortcuts[0].label = None;
        bad.scenes[2].id = "has space".into();
        let problems = bad.validate().unwrap_err().join("\n");
        for want in ["format = 2", "\"s1\": duplicate id", "shortcut \"late\" needs a label", "\"has space\""] {
            assert!(problems.contains(want), "{want} not in {problems}");
        }
        // Unknown fields are typos, not silently ignored data.
        let w = world_with(&CATALOG.replace("\"title\": \"A guess\"", "\"titel\": \"A guess\""));
        let e = w.game.scene_catalog().unwrap_err().to_string();
        assert!(e.contains("testgame.json") && e.contains("titel"), "{e}");
    }

    #[test]
    fn a_catalog_must_be_there_and_match_the_game() {
        let mut w = world();
        w.game.loom.config.catalog_dirs.clear();
        assert!(w.game.scenes(None).unwrap_err().to_string().contains("loom config set catalog_dirs"));
        let w = world_with(&CATALOG.replace("\"game\": \"testgame\"", "\"game\": \"othergame\""));
        assert!(w.game.scenes(None).unwrap_err().to_string().contains("not \"testgame\""));
    }

    #[test]
    fn scenes_are_listed_and_filtered_by_tag() {
        let w = world();
        let all = w.game.scenes(None).unwrap();
        assert!(all.can_apply && all.applied.is_none());
        assert_eq!(all.engine, "renpy");
        assert_eq!((all.shortcuts.len(), all.scenes.len(), all.filtered_out), (1, 3, 0));
        let tagged = w.game.scenes(Some("chapter-2")).unwrap();
        assert_eq!(tagged.scenes.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["s1", "s2"]);
        assert_eq!(tagged.shortcuts, []);
        assert_eq!(tagged.filtered_out, 2);
    }

    #[test]
    fn applying_a_shortcut_writes_a_generated_mod_and_not_the_game() {
        let w = world();
        let before = crate::fsx::walk_files(w.game.root()).unwrap();
        let r = w.game.apply_scene("late").unwrap();
        assert_eq!(r.output_mod, "Generated - Scenes");
        assert_eq!(r.files, ["game/loom_scene_jump.rpy"]);
        assert_eq!(r.label, "chapter3");
        assert_eq!(
            serde_json::Value::Object(r.state.clone()),
            serde_json::json!({ "speed": 0, "persistent.route_a": 10, "items": { "key": true } })
        );
        assert_eq!(crate::fsx::walk_files(w.game.root()).unwrap(), before, "the game folder is untouched");

        let text = std::fs::read_to_string(jump_file(&w)).unwrap();
        assert!(text.starts_with("# loom-scene: late\n"), "{text}");
        assert!(text.contains("if os.path.isfile(os.path.join(config.gamedir, \"loom_scene_jump.rpy\")):"));
        assert!(text.contains("config.label_overrides[\"start\"] = \"loom_scene_jump\""));
        assert!(text.contains("        loom_scene_set(\"speed\", 0)\n"));
        assert!(text.contains("        loom_scene_set(\"persistent.route_a\", 10)\n"));
        assert!(text.contains("        loom_scene_set(\"items\", {\"key\": True})\n"));
        assert!(text.ends_with("    jump chapter3\n"), "{text}");

        // An ordinary mod: on top, enabled, marked as generated, projected into the view.
        let mods = w.game.mods().unwrap();
        assert_eq!((mods[0].name.as_str(), mods[0].enabled), ("Generated - Scenes", true));
        assert_eq!(mods[0].meta.generated_by.as_deref(), Some("scenes"));
        assert_eq!(w.game.provider_of("game/loom_scene_jump.rpy"), Some(jump_file(&w)));
        let applied = w.game.scenes(None).unwrap().applied.unwrap();
        assert_eq!(applied, AppliedScene { id: "late".into(), output_mod: "Generated - Scenes".into(), enabled: true });
    }

    #[test]
    fn a_new_shortcut_replaces_the_old_one_and_its_compiled_copy() {
        let w = world();
        w.game.apply_scene("late").unwrap();
        // The game compiled it during a run: the copy is in the overwrite folder.
        let compiled = crate::paths::join_rel(&w.game.overwrite_dir(), "game/loom_scene_jump.rpyc");
        std::fs::create_dir_all(compiled.parent().unwrap()).unwrap();
        std::fs::write(&compiled, b"compiled").unwrap();
        std::fs::write(w.mod_file("Generated - Scenes", "game/stale.rpy"), b"old").unwrap();

        let r = w.game.apply_scene("s1").unwrap();
        assert!(!compiled.exists() && !w.mod_file("Generated - Scenes", "game/stale.rpy").exists());
        assert_eq!(r.removed, [compiled]);
        let text = std::fs::read_to_string(jump_file(&w)).unwrap();
        assert!(text.starts_with("# loom-scene: s1\n") && text.ends_with("    jump chapter2\n"), "{text}");
        assert!(!text.contains("route_a"), "the previous shortcut's state is gone");
        assert_eq!(w.game.mods().unwrap().iter().filter(|m| m.name == "Generated - Scenes").count(), 1);
        // An inferred label is applied, with a warning.
        assert_eq!(w.game.apply_scene("s2").unwrap().warnings.len(), 1);
    }

    #[test]
    fn disabling_the_mod_undoes_it_and_clear_removes_it() {
        let w = world();
        w.game.apply_scene("late").unwrap();
        w.game.set_mod_enabled("Generated - Scenes", false).unwrap();
        assert!(!w.game.scenes(None).unwrap().applied.unwrap().enabled);
        assert_eq!(w.game.provider_of("game/loom_scene_jump.rpy"), None);
        // Applying again turns it back on.
        w.game.apply_scene("late").unwrap();
        assert!(w.game.scenes(None).unwrap().applied.unwrap().enabled);

        let compiled = crate::paths::join_rel(&w.game.overwrite_dir(), "game/loom_scene_jump.rpyc");
        std::fs::create_dir_all(compiled.parent().unwrap()).unwrap();
        std::fs::write(&compiled, b"compiled").unwrap();
        let c = w.game.clear_scene().unwrap();
        assert_eq!(c.output_mod.as_deref(), Some("Generated - Scenes"));
        assert_eq!(c.removed, [compiled]);
        assert!(w.game.mods().unwrap().iter().all(|m| m.name != "Generated - Scenes"));
        assert!(w.game.scenes(None).unwrap().applied.is_none());
        let again = w.game.clear_scene().unwrap();
        assert!(again.output_mod.is_none() && again.removed.is_empty());
    }

    #[test]
    fn what_cannot_be_applied_says_why() {
        let w = world();
        let err = |id: &str| w.game.apply_scene(id).unwrap_err().to_string();
        assert!(err("nope").contains("no shortcut or scene \"nope\""));
        assert!(err("s3").contains("no label"));

        let w = world_with(&CATALOG.replace("\"label\": \"chapter2\"", "\"label\": \"chapter 2\""));
        assert!(w.game.apply_scene("s1").unwrap_err().to_string().contains("not a Ren'Py label"));
        let w = world_with(&CATALOG.replace("\"label\": \"chapter2\"", "\"label\": \"start\""));
        assert!(w.game.apply_scene("s1").unwrap_err().to_string().contains("label start"), "it would loop");
        let w = world_with(&CATALOG.replace("\"speed\": 0", "\"speed; import os\": 0"));
        assert!(w.game.apply_scene("s1").unwrap_err().to_string().contains("state key"));

        let w = world_with(&CATALOG.replace("\"engine\": \"renpy\"", "\"engine\": \"some-engine\""));
        let list = w.game.scenes(None).unwrap();
        assert!(!list.can_apply && list.scenes.len() == 3, "another engine's catalog can still be listed");
        assert!(w.game.apply_scene("s1").unwrap_err().to_string().contains("it can: renpy"));

        let w = world();
        std::fs::remove_dir_all(w.game.root().join("game")).unwrap();
        assert!(w.game.apply_scene("s1").unwrap_err().to_string().contains("not a Ren'Py game"));
        assert!(w.game.mods().unwrap().is_empty(), "nothing is written when the check fails");
    }
}
