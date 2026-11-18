//! FOMOD installers (`fomod/ModuleConfig.xml`).
//!
//! Many Nexus mods are not a folder to unpack but a small program: steps with
//! groups of options ("SE / AE / GOG build", "2K / 4K textures", "patch for
//! mod X") whose files are copied only for the options picked. Unpacking such
//! an archive as is installs the wrong build, every variant at once, or only
//! the first folder.
//!
//! This module reads the installer and resolves it **without a user**:
//!
//! 1. options the caller named (`choices`) are taken as given;
//! 2. otherwise the installer's own `typeDescriptor`s decide — evaluated
//!    against the game's version, the files present and the flags set by
//!    earlier steps, exactly as the spec says. A script extender mod's
//!    installer marks the build for the user's game version `Recommended`;
//! 3. when the installer says nothing, the text of the options is matched
//!    against the game's version and store (see [`crate::runtime::fit`]);
//! 4. when even that can't tell options apart, the first one is used and the
//!    group is reported as ambiguous, so an agent can answer it.
//!
//! Everything chosen, and why, is in the [`Outcome`].

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use roxmltree::{Document, Node};
use serde::Serialize;

use crate::error::{Error, Result};
use crate::runtime::{Fit, RuntimeInfo, Verdict, Version, fit};

// ------------------------------------------------------------------ model

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum GroupKind {
    SelectAll,
    SelectAny,
    SelectAtLeastOne,
    SelectAtMostOne,
    SelectExactlyOne,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum OptionKind {
    Required,
    Recommended,
    Optional,
    CouldBeUsable,
    NotUsable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileState {
    Active,
    Inactive,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Condition {
    File(String, FileState),
    Flag(String, String),
    /// The game is at least this version.
    Game(String),
    All(Vec<Condition>),
    Any(Vec<Condition>),
}

#[derive(Debug, Clone)]
enum TypeDescriptor {
    Fixed(OptionKind),
    Dependent { default: OptionKind, patterns: Vec<(Condition, OptionKind)> },
}

#[derive(Debug, Clone)]
struct FileItem {
    source: String,
    /// `None`: the same path as `source`.
    destination: Option<String>,
    is_folder: bool,
    always_install: bool,
    install_if_usable: bool,
    priority: i32,
}

#[derive(Debug, Clone)]
struct Opt {
    name: String,
    description: String,
    flags: Vec<(String, String)>,
    files: Vec<FileItem>,
    kind: TypeDescriptor,
}

#[derive(Debug, Clone)]
struct Group {
    name: String,
    kind: GroupKind,
    options: Vec<Opt>,
}

#[derive(Debug, Clone)]
struct Step {
    name: String,
    visible: Option<Condition>,
    groups: Vec<Group>,
}

/// A parsed `ModuleConfig.xml`.
#[derive(Debug, Clone)]
pub struct Fomod {
    pub name: String,
    required: Vec<FileItem>,
    steps: Vec<Step>,
    conditional: Vec<(Condition, Vec<FileItem>)>,
}

// ------------------------------------------------------------------ finding and reading

/// Where an extracted archive's installer is.
#[derive(Debug, Clone)]
pub struct Source {
    /// The folder `source=` paths are relative to (the one holding `fomod/`).
    pub base: PathBuf,
    pub config: PathBuf,
}

/// Finds `fomod/ModuleConfig.xml` in an extracted archive (at its root or in
/// a wrapper folder).
pub fn find(root: &Path) -> Option<Source> {
    fn go(dir: &Path, depth: usize) -> Option<Source> {
        let entries: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().collect();
        for e in &entries {
            if e.path().is_dir() && e.file_name().to_string_lossy().eq_ignore_ascii_case("fomod") {
                let cfg = std::fs::read_dir(e.path())
                    .ok()?
                    .flatten()
                    .find(|f| f.file_name().to_string_lossy().eq_ignore_ascii_case("ModuleConfig.xml"));
                if let Some(cfg) = cfg {
                    return Some(Source { base: dir.to_path_buf(), config: cfg.path() });
                }
            }
        }
        if depth >= 3 {
            return None;
        }
        entries.iter().filter(|e| e.path().is_dir()).find_map(|e| go(&e.path(), depth + 1))
    }
    go(root, 0)
}

/// Decodes the file (UTF-8 or UTF-16 with a BOM; Windows-1252 otherwise).
fn decode(bytes: &[u8]) -> String {
    let utf16 = |b: &[u8], le: bool| {
        let units: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| if le { u16::from_le_bytes(*c) } else { u16::from_be_bytes(*c) })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8(bytes.to_vec()).unwrap_or_else(|_| bytes.iter().map(|&b| b as char).collect()),
    }
}

/// Escapes `&` that doesn't start an entity (common in hand-written installers).
fn escape_loose_ampersands(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    for (i, c) in text.char_indices() {
        if c == '&' {
            let rest = &text[i + 1..];
            let semi = rest.find(';').filter(|&n| n <= 10);
            let entity = semi.is_some_and(|n| {
                let body = &rest[..n];
                !body.is_empty()
                    && (body.starts_with('#') || body.chars().all(|c| c.is_ascii_alphanumeric()))
                    && !body.contains(char::is_whitespace)
            });
            if !entity {
                out.push_str("&amp;");
                continue;
            }
        }
        out.push(c);
    }
    let _ = bytes;
    out
}

/// Reads and parses an installer file.
pub fn load(config: &Path) -> Result<Fomod> {
    let bytes = std::fs::read(config).map_err(|e| Error::invalid(format!("reading {}: {e}", config.display())))?;
    parse(&decode(&bytes)).map_err(|m| Error::invalid(format!("{}: {m}", config.display())))
}

fn tag(n: &Node) -> String {
    n.tag_name().name().to_ascii_lowercase()
}

fn children<'a, 'i>(n: &Node<'a, 'i>, name: &str) -> Vec<Node<'a, 'i>> {
    n.children().filter(|c| c.is_element() && tag(c) == name).collect()
}

fn child<'a, 'i>(n: &Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.is_element() && tag(c) == name)
}

fn attr(n: &Node, name: &str) -> Option<String> {
    n.attributes().find(|a| a.name().eq_ignore_ascii_case(name)).map(|a| a.value().to_owned())
}

fn text(n: &Node) -> String {
    n.text().unwrap_or("").trim().to_owned()
}

fn norm(path: &str) -> String {
    path.replace('\\', "/").split('/').filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/")
}

/// Sorts by `name` per the `order` attribute (`Explicit` keeps the file's order).
fn ordered<'a, 'i>(mut v: Vec<Node<'a, 'i>>, parent: &Node, name_attr: &str) -> Vec<Node<'a, 'i>> {
    match attr(parent, "order").map(|o| o.to_ascii_lowercase()).as_deref() {
        Some("ascending") => v.sort_by_key(|n| attr(n, name_attr).unwrap_or_default().to_lowercase()),
        Some("descending") => v.sort_by_key(|n| Reverse(attr(n, name_attr).unwrap_or_default().to_lowercase())),
        _ => {}
    }
    v
}

fn parse(xml: &str) -> std::result::Result<Fomod, String> {
    let repaired;
    let doc = if let Ok(doc) = Document::parse(xml) {
        doc
    } else {
        repaired = escape_loose_ampersands(xml);
        Document::parse(&repaired).map_err(|e| format!("not valid XML: {e}"))?
    };
    let root = doc.root_element();
    if tag(&root) != "config" {
        return Err(format!("the root element is <{}>, not <config>", root.tag_name().name()));
    }
    let name = child(&root, "modulename").map(|n| text(&n)).unwrap_or_default();
    let required = child(&root, "requiredinstallfiles").map(|n| files_of(&n)).unwrap_or_default();
    let mut steps = Vec::new();
    if let Some(is) = child(&root, "installsteps") {
        for s in ordered(children(&is, "installstep"), &is, "name") {
            let mut groups = Vec::new();
            if let Some(og) = child(&s, "optionalfilegroups") {
                for g in ordered(children(&og, "group"), &og, "name") {
                    groups.push(group_of(&g)?);
                }
            }
            steps.push(Step {
                name: attr(&s, "name").unwrap_or_default(),
                visible: child(&s, "visible").and_then(|v| condition_of(&v)),
                groups,
            });
        }
    }
    let mut conditional = Vec::new();
    if let Some(cfi) = child(&root, "conditionalfileinstalls")
        && let Some(patterns) = child(&cfi, "patterns")
    {
        for p in children(&patterns, "pattern") {
            let cond = child(&p, "dependencies").and_then(|d| condition_of(&d));
            let files = child(&p, "files").map(|f| files_of(&f)).unwrap_or_default();
            conditional.push((cond.unwrap_or(Condition::All(Vec::new())), files));
        }
    }
    Ok(Fomod { name, required, steps, conditional })
}

fn group_of(g: &Node) -> std::result::Result<Group, String> {
    let name = attr(g, "name").unwrap_or_default();
    let kind = match attr(g, "type").unwrap_or_default().to_ascii_lowercase().as_str() {
        "selectall" => GroupKind::SelectAll,
        "selectany" => GroupKind::SelectAny,
        "selectatleastone" => GroupKind::SelectAtLeastOne,
        "selectatmostone" => GroupKind::SelectAtMostOne,
        "selectexactlyone" => GroupKind::SelectExactlyOne,
        other => return Err(format!("group {name:?} has the unknown type {other:?}")),
    };
    let mut options = Vec::new();
    if let Some(plugins) = child(g, "plugins") {
        for p in ordered(children(&plugins, "plugin"), &plugins, "name") {
            let mut flags = Vec::new();
            if let Some(cf) = child(&p, "conditionflags") {
                for f in children(&cf, "flag") {
                    flags.push((attr(&f, "name").unwrap_or_default(), text(&f)));
                }
            }
            options.push(Opt {
                name: attr(&p, "name").unwrap_or_default(),
                description: child(&p, "description").map(|d| text(&d)).unwrap_or_default(),
                flags,
                files: child(&p, "files").map(|f| files_of(&f)).unwrap_or_default(),
                kind: child(&p, "typedescriptor").map_or(TypeDescriptor::Fixed(OptionKind::Optional), |t| type_of(&t)),
            });
        }
    }
    Ok(Group { name, kind, options })
}

fn option_kind(name: &str) -> OptionKind {
    match name.to_ascii_lowercase().as_str() {
        "required" => OptionKind::Required,
        "recommended" => OptionKind::Recommended,
        "couldbeusable" => OptionKind::CouldBeUsable,
        "notusable" => OptionKind::NotUsable,
        _ => OptionKind::Optional,
    }
}

fn type_of(td: &Node) -> TypeDescriptor {
    if let Some(t) = child(td, "type") {
        return TypeDescriptor::Fixed(option_kind(&attr(&t, "name").unwrap_or_default()));
    }
    let Some(dt) = child(td, "dependencytype") else { return TypeDescriptor::Fixed(OptionKind::Optional) };
    let default =
        child(&dt, "defaulttype").map_or(OptionKind::Optional, |t| option_kind(&attr(&t, "name").unwrap_or_default()));
    let mut patterns = Vec::new();
    if let Some(ps) = child(&dt, "patterns") {
        for p in children(&ps, "pattern") {
            let cond = child(&p, "dependencies").and_then(|d| condition_of(&d));
            let kind =
                child(&p, "type").map_or(OptionKind::Optional, |t| option_kind(&attr(&t, "name").unwrap_or_default()));
            patterns.push((cond.unwrap_or(Condition::All(Vec::new())), kind));
        }
    }
    TypeDescriptor::Dependent { default, patterns }
}

fn files_of(n: &Node) -> Vec<FileItem> {
    let flag = |c: &Node, name: &str| attr(c, name).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    n.children()
        .filter(|c| c.is_element() && matches!(tag(c).as_str(), "file" | "folder"))
        .map(|c| FileItem {
            source: norm(&attr(&c, "source").unwrap_or_default()),
            destination: attr(&c, "destination").map(|d| {
                let dir_like = d.ends_with(['/', '\\']);
                let n = norm(&d);
                if dir_like && !n.is_empty() { format!("{n}/") } else { n }
            }),
            is_folder: tag(&c) == "folder",
            always_install: flag(&c, "alwaysInstall"),
            install_if_usable: flag(&c, "installIfUsable"),
            priority: attr(&c, "priority").and_then(|p| p.trim().parse().ok()).unwrap_or(0),
        })
        .collect()
}

/// Reads a `<dependencies>` / `<visible>` element (`None` when it holds nothing).
fn condition_of(n: &Node) -> Option<Condition> {
    let mut parts = Vec::new();
    for c in n.children().filter(Node::is_element) {
        match tag(&c).as_str() {
            "filedependency" => {
                let state = match attr(&c, "state").unwrap_or_default().to_ascii_lowercase().as_str() {
                    "inactive" => FileState::Inactive,
                    "missing" => FileState::Missing,
                    _ => FileState::Active,
                };
                parts.push(Condition::File(norm(&attr(&c, "file").unwrap_or_default()), state));
            }
            "flagdependency" => {
                parts
                    .push(Condition::Flag(attr(&c, "flag").unwrap_or_default(), attr(&c, "value").unwrap_or_default()));
            }
            "gamedependency" => parts.push(Condition::Game(attr(&c, "version").unwrap_or_default())),
            "dependencies" => parts.extend(condition_of(&c)),
            // Mod-manager version checks: nothing to compare with.
            _ => {}
        }
    }
    if parts.is_empty() {
        return None;
    }
    let or = attr(n, "operator").is_some_and(|o| o.eq_ignore_ascii_case("or"));
    Some(if or { Condition::Any(parts) } else { Condition::All(parts) })
}

// ------------------------------------------------------------------ resolving

/// What conditions are evaluated against.
pub struct Env<'a> {
    /// The game's name, to prefer options named after it ("Skyrim Special Edition" over "Skyrim VR").
    pub game_name: &'a str,
    pub runtime: RuntimeInfo,
    /// Whether a file (relative to the game's data folder) is provided by the
    /// game or an enabled mod.
    pub has_file: Box<dyn Fn(&str) -> bool + 'a>,
}

/// Body frameworks an installer may ask about, the words its options use for
/// each, and files (relative to the data folder) that show it is installed.
const BODIES: &[(&str, &[&str], &[&str])] = &[
    ("CBBE 3BA", &["3ba", "3bbb", "cbbe"], &["3BBB.esp", "CalienteTools/BodySlide/SliderGroups/CBBE 3BA.xml"]),
    (
        "CBBE",
        &["cbbe"],
        &[
            "CBBE.esp",
            "CalienteTools/BodySlide/SliderGroups/CBBE.xml",
            "CalienteTools/BodySlide/SliderGroups/CBBE Creation Club.xml",
        ],
    ),
    ("BHUNP", &["bhunp", "unp"], &["BHUNP3BBB.esp", "BHUNP3BBBAdvanced.esp"]),
    ("UUNP", &["uunp", "unp"], &["CalienteTools/BodySlide/SliderGroups/UUNP.xml"]),
];

impl Env<'_> {
    /// The installed body frameworks: (name, the words that mean it).
    fn bodies(&self) -> Vec<(&'static str, &'static [&'static str])> {
        BODIES
            .iter()
            .filter(|(_, _, files)| files.iter().any(|f| (self.has_file)(f)))
            .map(|(name, words, _)| (*name, *words))
            .collect()
    }
}

/// The installed body an option is named after ("CBBE Body", "UNP version"), if any.
fn body_match(option: &str, bodies: &[(&'static str, &'static [&'static str])]) -> Option<&'static str> {
    let words: Vec<String> = option.to_lowercase().split(|c: char| !c.is_alphanumeric()).map(str::to_owned).collect();
    bodies.iter().find(|(_, names)| names.iter().any(|n| words.iter().any(|w| w == n))).map(|(name, _)| *name)
}

/// `1.7` → `1.7.0.0`; `1.6.1170` → `1.6.1170.0`.
fn loose_version(s: &str) -> Option<Version> {
    let mut it = s.trim().split('.').map(|p| p.trim().parse::<u32>().ok());
    let mut next = || it.next().unwrap_or(Some(0));
    Some(Version { major: next()?, minor: next()?, build: next()?, revision: next()? })
}

impl Condition {
    fn eval(&self, env: &Env, flags: &BTreeMap<String, String>) -> bool {
        match self {
            Condition::File(f, FileState::Active) => (env.has_file)(f),
            Condition::File(f, FileState::Missing) => !(env.has_file)(f),
            Condition::File(_, FileState::Inactive) => false,
            Condition::Flag(name, value) => flags.get(name).is_some_and(|v| v == value),
            Condition::Game(min) => match (env.runtime.version, loose_version(min)) {
                (Some(have), Some(want)) => have >= want,
                _ => true,
            },
            Condition::All(v) => v.iter().all(|c| c.eval(env, flags)),
            Condition::Any(v) => v.iter().any(|c| c.eval(env, flags)),
        }
    }
}

impl TypeDescriptor {
    fn eval(&self, env: &Env, flags: &BTreeMap<String, String>) -> OptionKind {
        match self {
            TypeDescriptor::Fixed(k) => *k,
            TypeDescriptor::Dependent { default, patterns } => {
                patterns.iter().find(|(c, _)| c.eval(env, flags)).map_or(*default, |(_, k)| *k)
            }
        }
    }
}

/// One file or folder to copy out of the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    /// Relative to [`Source::base`], `/`-separated.
    pub from: String,
    /// Relative to the game's data folder, `/`-separated; a file path for a
    /// file and a folder path for a folder (empty: the data folder itself).
    pub to: String,
    pub is_folder: bool,
}

/// An option as shown to whoever answers the installer.
#[derive(Debug, Clone, Serialize)]
pub struct OptionInfo {
    pub name: String,
    /// The installer's own description, shortened.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub kind: OptionKind,
    pub selected: bool,
    /// Why it is selected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// How it fits the game's version and store, when the text says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<Fit>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GroupInfo {
    pub name: String,
    pub kind: GroupKind,
    pub options: Vec<OptionInfo>,
    /// Nothing told the options apart: the first was used. Name another with
    /// `choices` if it is wrong.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ambiguous: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct StepInfo {
    pub name: String,
    pub groups: Vec<GroupInfo>,
}

/// The result of running an installer.
#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub name: String,
    pub steps: Vec<StepInfo>,
    /// Choices that matched nothing visible (a step hidden by an earlier answer).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unused_choices: Vec<String>,
    #[serde(skip)]
    pub copies: Vec<Copy>,
}

impl Outcome {
    /// What was picked, as short lines: `Group: Option (why)`.
    pub fn chosen(&self) -> Vec<String> {
        let mut out = Vec::new();
        for s in &self.steps {
            for g in &s.groups {
                for o in g.options.iter().filter(|o| o.selected) {
                    out.push(format!(
                        "{}: {}{}",
                        g.name,
                        o.name,
                        o.why.as_ref().map_or(String::new(), |w| format!(" ({w})"))
                    ));
                }
            }
        }
        out
    }

    /// Groups whose answer was a guess.
    pub fn ambiguous(&self) -> Vec<String> {
        self.steps
            .iter()
            .flat_map(|s| &s.groups)
            .filter(|g| g.ambiguous)
            .map(|g| {
                format!("{}: {}", g.name, g.options.iter().map(|o| o.name.as_str()).collect::<Vec<_>>().join(" | "))
            })
            .collect()
    }
}

fn shorten(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let mut out: String = flat.chars().take(max).collect();
    out.push('…');
    out
}

/// `(step, group, option)` of every option a choice named.
type Coords = (usize, usize, usize);

impl Fomod {
    fn all_options(&self) -> impl Iterator<Item = (Coords, &Group, &Opt)> {
        self.steps.iter().enumerate().flat_map(|(si, s)| {
            s.groups
                .iter()
                .enumerate()
                .flat_map(move |(gi, g)| g.options.iter().enumerate().map(move |(oi, o)| ((si, gi, oi), g, o)))
        })
    }

    /// `Group > Option` of an option, for messages.
    fn label(&self, (si, gi, oi): Coords) -> String {
        let g = &self.steps[si].groups[gi];
        format!("{} > {}", g.name, g.options[oi].name)
    }

    /// Turns each choice (`Option` or `Group > Option`) into the options it
    /// may name, or says why it names none. Several candidates are fine as
    /// long as only one of them ends up in a step the installer shows (the
    /// same group repeated in a 16:9 and a 21:9 step); `resolve` checks that.
    fn resolve_choices(&self, choices: &[String]) -> Result<Vec<(String, Vec<Coords>)>> {
        let mut out = Vec::new();
        for choice in choices {
            let (group, name) = match choice.split_once(" > ") {
                Some((g, n)) => (Some(g.trim()), n.trim()),
                None => (None, choice.trim()),
            };
            let in_group = |g: &Group| group.is_none_or(|want| g.name.eq_ignore_ascii_case(want));
            let exact: Vec<Coords> = self
                .all_options()
                .filter(|(_, g, o)| in_group(g) && o.name.trim().eq_ignore_ascii_case(name))
                .map(|(c, _, _)| c)
                .collect();
            let found = if exact.is_empty() {
                let lower = name.to_lowercase();
                self.all_options()
                    .filter(|(_, g, o)| in_group(g) && o.name.to_lowercase().contains(&lower))
                    .map(|(c, _, _)| c)
                    .collect()
            } else {
                exact
            };
            if found.is_empty() {
                let known: Vec<_> = self.all_options().take(12).map(|(c, _, _)| self.label(c)).collect();
                return Err(Error::invalid(format!(
                    "the installer has no option {choice:?}; options are: {}",
                    known.join("; ")
                )));
            }
            out.push((choice.clone(), found));
        }
        Ok(out)
    }

    fn ambiguous_choice(&self, choice: &str, candidates: &[Coords]) -> Error {
        let names: Vec<_> = candidates.iter().map(|c| self.label(*c)).collect();
        Error::invalid(format!(
            "{choice:?} matches several options ({}); write it as \"Group > Option\"",
            names.join("; ")
        ))
    }

    /// Runs the installer. `choices` name options (`Option` or
    /// `Group > Option`, case-insensitive; a unique part of the name is
    /// enough); groups they don't mention are decided automatically.
    pub fn resolve(&self, env: &Env, choices: &[String]) -> Result<Outcome> {
        let wanted = self.resolve_choices(choices)?;
        let bodies = env.bodies();
        // The option each choice landed on, in a step the installer showed.
        let mut applied: Vec<Option<Coords>> = vec![None; wanted.len()];
        let mut flags: BTreeMap<String, String> = BTreeMap::new();
        let mut steps = Vec::new();
        let mut picked: Vec<(Coords, bool)> = Vec::new(); // (option, selected)
        let mut copies: Vec<(i32, Copy)> = Vec::new();
        let mut order = 0usize;
        let mut add = |item: &FileItem, copies: &mut Vec<(i32, Copy)>| {
            copies.push((item.priority, copy_of(item)));
            order += 1;
        };
        for item in &self.required {
            add(item, &mut copies);
        }

        for (si, step) in self.steps.iter().enumerate() {
            if step.visible.as_ref().is_some_and(|v| !v.eval(env, &flags)) {
                continue;
            }
            let mut groups = Vec::new();
            for (gi, group) in step.groups.iter().enumerate() {
                let kinds: Vec<OptionKind> = group.options.iter().map(|o| o.kind.eval(env, &flags)).collect();
                let fits: Vec<Fit> = group
                    .options
                    .iter()
                    .map(|o| {
                        let sources: Vec<&str> = o.files.iter().map(|f| f.source.as_str()).collect();
                        fit(&format!("{} {} {}", o.name, o.description, sources.join(" ")), &env.runtime)
                    })
                    .collect();
                let mut mine: Vec<usize> = Vec::new();
                for (i, (choice, candidates)) in wanted.iter().enumerate() {
                    let here: Vec<Coords> = candidates.iter().copied().filter(|c| c.0 == si && c.1 == gi).collect();
                    match (here.as_slice(), applied[i]) {
                        ([], _) => {}
                        ([c], None) => {
                            applied[i] = Some(*c);
                            mine.push(c.2);
                        }
                        // The same question asked again in a later step under
                        // the same group name (BnP asks "Younger or older"
                        // for humans, then for elves): the answer is meant for both.
                        ([c], Some(prev))
                            if self.steps[prev.0].groups[prev.1].name.eq_ignore_ascii_case(&group.name) =>
                        {
                            mine.push(c.2);
                        }
                        _ => {
                            let mut shown: Vec<Coords> = applied[i].into_iter().collect();
                            shown.extend(here);
                            return Err(self.ambiguous_choice(choice, &shown));
                        }
                    }
                }
                let affinity: Vec<usize> =
                    group.options.iter().map(|o| name_affinity(&o.name, env.game_name)).collect();
                let body: Vec<Option<&str>> = group.options.iter().map(|o| body_match(&o.name, &bodies)).collect();
                let (selection, ambiguous) = select(group, &kinds, &fits, &affinity, &body, &mine)?;
                let mut options = Vec::new();
                for (oi, opt) in group.options.iter().enumerate() {
                    let why = selection.iter().find(|(i, _)| *i == oi).map(|(_, w)| w.clone());
                    let selected = why.is_some();
                    if selected {
                        for (k, v) in &opt.flags {
                            flags.insert(k.clone(), v.clone());
                        }
                        picked.push(((si, gi, oi), true));
                        for item in &opt.files {
                            add(item, &mut copies);
                        }
                    } else {
                        for item in &opt.files {
                            if item.always_install || (item.install_if_usable && kinds[oi] != OptionKind::NotUsable) {
                                add(item, &mut copies);
                            }
                        }
                    }
                    options.push(OptionInfo {
                        name: opt.name.clone(),
                        description: shorten(&opt.description, 240),
                        kind: kinds[oi],
                        selected,
                        why,
                        fit: (fits[oi].verdict != Verdict::Unknown).then(|| fits[oi].clone()),
                    });
                }
                groups.push(GroupInfo { name: group.name.clone(), kind: group.kind, options, ambiguous });
            }
            steps.push(StepInfo { name: step.name.clone(), groups });
        }
        for (cond, files) in &self.conditional {
            if cond.eval(env, &flags) {
                for item in files {
                    add(item, &mut copies);
                }
            }
        }
        let _ = picked;
        // Higher priority is applied later and so wins; equal priorities keep their order.
        copies.sort_by_key(|(p, _)| *p);
        let unused_choices =
            wanted.iter().zip(&applied).filter(|(_, a)| a.is_none()).map(|((c, _), _)| c.clone()).collect();
        Ok(Outcome {
            name: self.name.clone(),
            steps,
            unused_choices,
            copies: copies.into_iter().map(|(_, c)| c).collect(),
        })
    }
}

/// How many words of an option's name are words of the game's name.
fn name_affinity(option: &str, game: &str) -> usize {
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() >= 3 && !matches!(*w, "the" | "and" | "for"))
            .map(str::to_owned)
            .collect()
    };
    let game = words(game);
    words(option).iter().filter(|w| game.contains(w)).count()
}

fn copy_of(item: &FileItem) -> Copy {
    let to = match (&item.destination, item.is_folder) {
        (None, _) => item.source.clone(),
        (Some(d), true) => d.trim_end_matches('/').to_owned(),
        (Some(d), false) => {
            // A destination ending in a separator (or empty) is a folder to put the file in.
            if d.is_empty() || d.ends_with('/') {
                let name = item.source.rsplit('/').next().unwrap_or("");
                format!("{d}{name}")
            } else {
                d.clone()
            }
        }
    };
    Copy { from: item.source.clone(), to, is_folder: item.is_folder }
}

/// Picks the options of one group: `(index, why)`, and whether it was a guess.
fn select(
    group: &Group,
    kinds: &[OptionKind],
    fits: &[Fit],
    affinity: &[usize],
    body: &[Option<&str>],
    wanted: &[usize],
) -> Result<(Vec<(usize, String)>, bool)> {
    let n = group.options.len();
    let usable = |i: usize| kinds[i] != OptionKind::NotUsable;
    let name = |i: usize| group.options[i].name.as_str();

    if !wanted.is_empty() {
        if let Some(&bad) = wanted.iter().find(|&&i| !usable(i)) {
            return Err(Error::invalid(format!(
                "option {:?} of {:?} can't be used here (the installer marks it not usable for this setup)",
                name(bad),
                group.name
            )));
        }
        let mut picked: Vec<(usize, String)> = wanted.iter().map(|&i| (i, "your choice".to_owned())).collect();
        picked.sort_by_key(|(i, _)| *i);
        picked.dedup_by_key(|(i, _)| *i);
        if matches!(group.kind, GroupKind::SelectExactlyOne | GroupKind::SelectAtMostOne) && picked.len() > 1 {
            return Err(Error::invalid(format!(
                "{:?} allows one option and {} were chosen: {}",
                group.name,
                picked.len(),
                picked.iter().map(|(i, _)| name(*i)).collect::<Vec<_>>().join(", ")
            )));
        }
        // Required options come along whatever was chosen.
        let missing: Vec<usize> =
            (0..n).filter(|&i| kinds[i] == OptionKind::Required && !picked.iter().any(|(p, _)| *p == i)).collect();
        picked.extend(missing.into_iter().map(|i| (i, "required".to_owned())));
        picked.sort_by_key(|(i, _)| *i);
        return Ok((picked, false));
    }

    let usable_ids: Vec<usize> = (0..n).filter(|&i| usable(i)).collect();
    let recommended: Vec<usize> = (0..n).filter(|&i| kinds[i] == OptionKind::Recommended).collect();
    let required: Vec<(usize, String)> =
        (0..n).filter(|&i| kinds[i] == OptionKind::Required).map(|i| (i, "required".to_owned())).collect();
    let recommended_why = |i: usize| {
        if fits[i].verdict == Verdict::Match {
            format!("recommended by the installer; {}", fits[i].reason)
        } else {
            "recommended by the installer".to_owned()
        }
    };
    // The best of `pool` for this game, why, and whether others tied with it.
    let top = |pool: &[usize]| -> Option<(usize, String, bool)> {
        let key = |i: usize| (fits[i].score, body[i].is_some(), affinity[i]);
        let best = pool.iter().copied().max_by_key(|&i| (key(i), Reverse(i)))?;
        let tied = pool.iter().filter(|&&i| key(i) == key(best)).count() > 1;
        let why = if kinds[best] == OptionKind::Recommended {
            recommended_why(best)
        } else if fits[best].score > 0 {
            format!("fits the game: {}", fits[best].reason)
        } else if let Some(b) = body[best].filter(|_| !tied) {
            format!("matches the installed body ({b})")
        } else if affinity[best] > 0 && !tied {
            "named after the game".to_owned()
        } else if pool.len() == 1 {
            "the only option".to_owned()
        } else {
            "first option; nothing tells them apart".to_owned()
        };
        Some((best, why, tied))
    };

    match group.kind {
        GroupKind::SelectAll => {
            let all = usable_ids
                .iter()
                .map(|&i| {
                    (i, if kinds[i] == OptionKind::Required { "required" } else { "all are installed" }.to_owned())
                })
                .collect();
            Ok((all, false))
        }
        GroupKind::SelectAny => {
            let mut out = required;
            for &i in &usable_ids {
                if out.iter().any(|(p, _)| *p == i) {
                    continue;
                }
                if kinds[i] == OptionKind::Recommended {
                    out.push((i, recommended_why(i)));
                } else if fits[i].verdict == Verdict::Match {
                    out.push((i, format!("fits the game: {}", fits[i].reason)));
                }
            }
            out.sort_by_key(|(i, _)| *i);
            Ok((out, false))
        }
        GroupKind::SelectAtMostOne => {
            if !required.is_empty() {
                return Ok((required, false));
            }
            let pool = if recommended.is_empty() {
                usable_ids.iter().copied().filter(|&i| fits[i].score > 0).collect()
            } else {
                recommended
            };
            Ok((top(&pool).map(|(i, why, _)| vec![(i, why)]).unwrap_or_default(), false))
        }
        GroupKind::SelectExactlyOne => {
            if let Some(first) = required.into_iter().next() {
                return Ok((vec![first], false));
            }
            let pool = if recommended.is_empty() { usable_ids } else { recommended };
            Ok(match top(&pool) {
                Some((i, why, tied)) => (vec![(i, why)], tied),
                None => (Vec::new(), false),
            })
        }
        GroupKind::SelectAtLeastOne => {
            let mut out = required;
            for &i in &recommended {
                if !out.iter().any(|(p, _)| *p == i) {
                    out.push((i, recommended_why(i)));
                }
            }
            if !out.is_empty() {
                out.sort_by_key(|(i, _)| *i);
                return Ok((out, false));
            }
            Ok(match top(&usable_ids) {
                Some((i, why, tied)) => (vec![(i, why)], tied),
                None => (Vec::new(), false),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::Store;

    const GOG_1179: RuntimeInfo = RuntimeInfo {
        version: Some(Version { major: 1, minor: 6, build: 1179, revision: 0 }),
        store: Some(Store::Gog),
    };

    fn env(rt: RuntimeInfo, has: &dyn Fn(&str) -> bool) -> Env<'_> {
        Env {
            game_name: "The Elder Scrolls V: Skyrim Special Edition",
            runtime: rt,
            has_file: Box::new(move |f| has(f)),
        }
    }

    fn no_files(_: &str) -> bool {
        false
    }

    /// The real po3 Papyrus Extender installer, shortened.
    const BUILDS: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<config><moduleName>Builds</moduleName>
<requiredInstallFiles><folder source="Required" destination="" /></requiredInstallFiles>
<installSteps order="Explicit"><installStep name="Main"><optionalFileGroups order="Explicit">
<group name="DLL" type="SelectExactlyOne"><plugins order="Explicit">
<plugin name="SSE/AE v1.7.104+"><description>For 1.7.104 or higher.</description>
 <files><folder source="AE/SKSE/Plugins" destination="SKSE/Plugins" priority="0" /></files>
 <typeDescriptor><dependencyType><defaultType name="Optional" /><patterns>
  <pattern><dependencies><gameDependency version="1.7" /></dependencies><type name="Recommended" /></pattern>
  <pattern><dependencies><gameDependency version="1.6.1170" /></dependencies><type name="Optional" /></pattern>
 </patterns></dependencyType></typeDescriptor></plugin>
<plugin name="SSE/AE v1.6.1170"><description>1.6.1170 (Steam) or 1.6.1179 (GOG).</description>
 <files><folder source="AE1170/SKSE/Plugins" destination="SKSE/Plugins" priority="0" /></files>
 <typeDescriptor><dependencyType><defaultType name="Optional" /><patterns>
  <pattern><dependencies><gameDependency version="1.7" /></dependencies><type name="Optional" /></pattern>
  <pattern><dependencies><gameDependency version="1.6.1170" /></dependencies><type name="Recommended" /></pattern>
 </patterns></dependencyType></typeDescriptor></plugin>
<plugin name="SSE v1.5.97"><description>1.5.97.</description>
 <files><folder source="SE/SKSE/Plugins" destination="SKSE/Plugins" priority="0" /></files>
 <typeDescriptor><dependencyType><defaultType name="Optional" /><patterns>
  <pattern><dependencies><gameDependency version="1.5" /></dependencies><type name="Recommended" /></pattern>
 </patterns></dependencyType></typeDescriptor></plugin>
</plugins></group></optionalFileGroups></installStep></installSteps></config>"#;

    fn selected(o: &Outcome) -> Vec<String> {
        o.steps
            .iter()
            .flat_map(|s| &s.groups)
            .flat_map(|g| &g.options)
            .filter(|o| o.selected)
            .map(|o| o.name.clone())
            .collect()
    }

    #[test]
    fn the_installer_picks_the_build_for_the_games_version() {
        let f = parse(BUILDS).unwrap();
        let o = f.resolve(&env(GOG_1179, &no_files), &[]).unwrap();
        assert_eq!(selected(&o), ["SSE/AE v1.6.1170"]);
        assert!(!o.steps[0].groups[0].ambiguous);
        // The unconditional folder comes first, then the chosen build.
        assert_eq!(
            o.copies,
            [
                Copy { from: "Required".into(), to: String::new(), is_folder: true },
                Copy { from: "AE1170/SKSE/Plugins".into(), to: "SKSE/Plugins".into(), is_folder: true },
            ]
        );
        let new = RuntimeInfo { version: Some(Version::new(1, 7, 104)), store: Some(Store::Steam) };
        assert_eq!(selected(&f.resolve(&env(new, &no_files), &[]).unwrap()), ["SSE/AE v1.7.104+"]);
        let old = RuntimeInfo { version: Some(Version::new(1, 5, 97)), store: None };
        assert_eq!(selected(&f.resolve(&env(old, &no_files), &[]).unwrap()), ["SSE v1.5.97"]);
    }

    #[test]
    fn choices_override_the_installer() {
        let f = parse(BUILDS).unwrap();
        let o = f.resolve(&env(GOG_1179, &no_files), &["v1.5.97".into()]).unwrap();
        assert_eq!(selected(&o), ["SSE v1.5.97"]);
        assert_eq!(o.steps[0].groups[0].options[2].why.as_deref(), Some("your choice"));
        let o = f.resolve(&env(GOG_1179, &no_files), &["DLL > sse v1.5.97".into()]).unwrap();
        assert_eq!(selected(&o), ["SSE v1.5.97"]);
    }

    #[test]
    fn bad_choices_are_explained() {
        let f = parse(BUILDS).unwrap();
        let e = |c: &str| f.resolve(&env(GOG_1179, &no_files), &[c.into()]).unwrap_err().to_string();
        assert!(e("nothing like it").contains("has no option"), "{}", e("nothing like it"));
        assert!(e("SSE").contains("matches several options"), "{}", e("SSE"));
        let two =
            f.resolve(&env(GOG_1179, &no_files), &["v1.5.97".into(), "v1.6.1170".into()]).unwrap_err().to_string();
        assert!(two.contains("allows one option"), "{two}");
    }

    #[test]
    fn a_question_repeated_under_the_same_group_name_takes_one_answer() {
        let group = |n: &str| {
            format!(
                r#"<group name="{n}" type="SelectExactlyOne"><plugins>
<plugin name="Mature"><files><folder source="{n}m" /></files></plugin>
<plugin name="Young"><files><folder source="{n}y" /></files></plugin>
</plugins></group>"#
            )
        };
        let xml = format!(
            r#"<config><moduleName>M</moduleName><installSteps>
<installStep name="Humans"><optionalFileGroups>{}</optionalFileGroups></installStep>
<installStep name="Elves"><optionalFileGroups>{}</optionalFileGroups></installStep>
<installStep name="Vampires"><optionalFileGroups>{}</optionalFileGroups></installStep>
</installSteps></config>"#,
            group("Younger or older"),
            group("Younger or older").replace("{n}", "e"),
            group("Vampire")
        );
        let f = parse(&xml).unwrap();
        let o = f.resolve(&env(GOG_1179, &no_files), &["Younger or older > Young".into()]).unwrap();
        assert_eq!(selected(&o), ["Young", "Young", "Mature"]);
        // A bare name still has to say which group when other groups have it too.
        assert!(f.resolve(&env(GOG_1179, &no_files), &["Young".into()]).is_err());
    }

    #[test]
    fn without_type_info_the_text_is_matched_to_the_game() {
        let xml = r#"<config><moduleName>M</moduleName><installSteps><installStep name="S"><optionalFileGroups>
<group name="Build" type="SelectExactlyOne"><plugins>
<plugin name="Steam 1.6.1170"><files><folder source="steam" /></files></plugin>
<plugin name="GOG 1.6.1179"><files><folder source="gog" /></files></plugin>
<plugin name="Old 1.5.97"><files><folder source="old" /></files></plugin>
</plugins></group></optionalFileGroups></installStep></installSteps></config>"#;
        let o = parse(xml).unwrap().resolve(&env(GOG_1179, &no_files), &[]).unwrap();
        assert_eq!(selected(&o), ["GOG 1.6.1179"]);
        assert!(o.steps[0].groups[0].options[1].why.as_deref().unwrap().starts_with("fits the game"));
        assert!(!o.steps[0].groups[0].ambiguous);
    }

    #[test]
    fn the_option_named_after_the_game_wins_a_tie() {
        let xml = r#"<config><moduleName>M</moduleName><installSteps><installStep name="S"><optionalFileGroups>
<group name="Game Version" type="SelectExactlyOne"><plugins>
<plugin name="Skyrim VR"><files><folder source="vr" /></files></plugin>
<plugin name="Skyrim Special Edition"><files><folder source="se" /></files></plugin>
</plugins></group></optionalFileGroups></installStep></installSteps></config>"#;
        let o = parse(xml).unwrap().resolve(&env(GOG_1179, &no_files), &[]).unwrap();
        assert_eq!(selected(&o), ["Skyrim Special Edition"]);
        assert!(!o.steps[0].groups[0].ambiguous);
        assert_eq!(o.steps[0].groups[0].options[1].why.as_deref(), Some("named after the game"));
        assert_eq!(name_affinity("The Skyrim", "The Elder Scrolls V: Skyrim Special Edition"), 1);
    }

    #[test]
    fn an_unanswerable_group_is_reported_not_hidden() {
        let xml = r#"<config><moduleName>M</moduleName><installSteps><installStep name="S"><optionalFileGroups>
<group name="Look" type="SelectExactlyOne"><plugins>
<plugin name="Red"><files><folder source="red" /></files></plugin>
<plugin name="Blue"><files><folder source="blue" /></files></plugin>
</plugins></group></optionalFileGroups></installStep></installSteps></config>"#;
        let o = parse(xml).unwrap().resolve(&env(GOG_1179, &no_files), &[]).unwrap();
        assert_eq!(selected(&o), ["Red"]);
        assert!(o.steps[0].groups[0].ambiguous);
        assert_eq!(o.ambiguous(), ["Look: Red | Blue"]);
    }

    #[test]
    fn flags_visibility_and_conditional_installs() {
        let xml = r#"<config><moduleName>M</moduleName>
<installSteps order="Explicit">
 <installStep name="Pick"><optionalFileGroups><group name="Variant" type="SelectExactlyOne"><plugins>
   <plugin name="Full"><conditionFlags><flag name="full">on</flag></conditionFlags><files><folder source="full" destination="" /></files>
     <typeDescriptor><type name="Recommended"/></typeDescriptor></plugin>
   <plugin name="Lite"><conditionFlags><flag name="full">off</flag></conditionFlags><files><folder source="lite" destination="" /></files></plugin>
 </plugins></group></optionalFileGroups></installStep>
 <installStep name="Extras"><visible><flagDependency flag="full" value="on"/></visible><optionalFileGroups>
   <group name="Extra" type="SelectAny"><plugins>
     <plugin name="Hi-res"><files><file source="hires.dds" destination="textures/" /></files></plugin>
     <plugin name="Needed"><files><file source="needed.esp" /></files><typeDescriptor><type name="Required"/></typeDescriptor></plugin>
   </plugins></group></optionalFileGroups></installStep>
</installSteps>
<conditionalFileInstalls><patterns>
 <pattern><dependencies operator="And"><flagDependency flag="full" value="on"/><fileDependency file="Patch Target.esp" state="Active"/></dependencies>
   <files><file source="patch.esp" destination="patch.esp" priority="5"/></files></pattern>
</patterns></conditionalFileInstalls></config>"#;
        let f = parse(xml).unwrap();
        let has = |n: &str| n == "Patch Target.esp";
        let o = f.resolve(&env(GOG_1179, &has), &[]).unwrap();
        assert_eq!(selected(&o), ["Full", "Needed"]);
        let to: Vec<_> = o.copies.iter().map(|c| c.to.as_str()).collect();
        // Required first, a destination ending in "/" is a folder for the file, high priority last.
        assert_eq!(to, ["", "needed.esp", "patch.esp"]);

        // Without the target plugin there is no patch.
        let o = f.resolve(&env(GOG_1179, &no_files), &[]).unwrap();
        assert!(!o.copies.iter().any(|c| c.to == "patch.esp"));

        // Answering "Lite" hides the extras step entirely, and says so.
        let o = f.resolve(&env(GOG_1179, &no_files), &["Lite".into(), "Hi-res".into()]).unwrap();
        assert_eq!(selected(&o), ["Lite"]);
        assert_eq!(o.steps.len(), 1);
        assert_eq!(o.unused_choices, ["Hi-res"]);

        // A file destination ending in "/" keeps the file name.
        let o = f.resolve(&env(GOG_1179, &has), &["Hi-res".into()]).unwrap();
        assert!(o.copies.iter().any(|c| c.to == "textures/hires.dds" && !c.is_folder));
    }

    #[test]
    fn a_choice_names_the_option_in_the_step_that_is_shown() {
        // The same group in a 16:9 and a 21:9 step, only one of them shown.
        let step = |ratio: &str| {
            format!(
                r#"<installStep name="Addons {ratio}"><visible><flagDependency flag="ratio" value="{ratio}"/></visible>
<optionalFileGroups><group name="Patches" type="SelectAny"><plugins>
<plugin name="Experience"><files><folder source="{ratio}/exp" destination="" /></files></plugin>
<plugin name="Other"><files><folder source="{ratio}/other" destination="" /></files></plugin>
</plugins></group></optionalFileGroups></installStep>"#
            )
        };
        let xml = format!(
            r#"<config><moduleName>M</moduleName><installSteps order="Explicit">
<installStep name="Ratio"><optionalFileGroups><group name="Ratio" type="SelectExactlyOne"><plugins>
<plugin name="16:9"><conditionFlags><flag name="ratio">169</flag></conditionFlags><files /></plugin>
<plugin name="21:9"><conditionFlags><flag name="ratio">219</flag></conditionFlags><files /></plugin>
</plugins></group></optionalFileGroups></installStep>{}{}</installSteps></config>"#,
            step("169"),
            step("219")
        );
        let f = parse(&xml).unwrap();
        let o = f.resolve(&env(GOG_1179, &no_files), &["21:9".into(), "Experience".into()]).unwrap();
        assert_eq!(selected(&o), ["21:9", "Experience"]);
        assert!(o.copies.iter().any(|c| c.from == "219/exp"), "{:?}", o.copies);
        assert_eq!(o.unused_choices, Vec::<String>::new());
        // Two options in a shown group are still ambiguous.
        let e = f.resolve(&env(GOG_1179, &no_files), &["e".into()]).unwrap_err().to_string();
        assert!(e.contains("matches several options"), "{e}");
    }

    #[test]
    fn not_usable_options_are_never_picked_nor_allowed() {
        let xml = r#"<config><moduleName>M</moduleName><installSteps><installStep name="S"><optionalFileGroups>
<group name="G" type="SelectExactlyOne"><plugins>
<plugin name="Needs Mod"><typeDescriptor><dependencyType><defaultType name="NotUsable"/><patterns>
  <pattern><dependencies><fileDependency file="Mod.esp" state="Active"/></dependencies><type name="Recommended"/></pattern>
</patterns></dependencyType></typeDescriptor><files><folder source="a"/></files></plugin>
<plugin name="Plain"><files><folder source="b"/></files></plugin>
</plugins></group></optionalFileGroups></installStep></installSteps></config>"#;
        let f = parse(xml).unwrap();
        assert_eq!(selected(&f.resolve(&env(GOG_1179, &no_files), &[]).unwrap()), ["Plain"]);
        assert!(f.resolve(&env(GOG_1179, &no_files), &["Needs Mod".into()]).is_err());
        let has = |n: &str| n == "Mod.esp";
        assert_eq!(selected(&f.resolve(&env(GOG_1179, &has), &[]).unwrap()), ["Needs Mod"]);
    }

    #[test]
    fn select_all_and_required_groups() {
        let xml = r#"<config><moduleName>M</moduleName><installSteps><installStep name="S"><optionalFileGroups>
<group name="All" type="SelectAll"><plugins>
<plugin name="One"><files><folder source="1"/></files></plugin>
<plugin name="Two"><files><folder source="2"/></files></plugin>
</plugins></group>
<group name="Any" type="SelectAny"><plugins>
<plugin name="Nope"><files><folder source="3"/></files></plugin>
<plugin name="Yep"><typeDescriptor><type name="Recommended"/></typeDescriptor><files><folder source="4"/></files></plugin>
</plugins></group>
<group name="AtMost" type="SelectAtMostOne"><plugins>
<plugin name="Skip"><files><folder source="5"/></files></plugin>
</plugins></group>
</optionalFileGroups></installStep></installSteps></config>"#;
        let o = parse(xml).unwrap().resolve(&env(GOG_1179, &no_files), &[]).unwrap();
        assert_eq!(selected(&o), ["One", "Two", "Yep"]);
    }

    #[test]
    fn encodings_and_sloppy_xml() {
        let text = "<?xml version=\"1.0\" encoding=\"utf-16\"?><config><moduleName>Café</moduleName></config>";
        let mut utf16: Vec<u8> = vec![0xFF, 0xFE];
        for u in text.encode_utf16() {
            utf16.extend(u.to_le_bytes());
        }
        assert_eq!(parse(&decode(&utf16)).unwrap().name, "Café");
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend(text.as_bytes());
        assert_eq!(parse(&decode(&bom)).unwrap().name, "Café");
        // A raw & (in a name) and Windows-1252 bytes.
        let sloppy = decode(b"<config><moduleName>Rock & Roll caf\xe9</moduleName></config>");
        assert_eq!(parse(&sloppy).unwrap().name, "Rock & Roll café");
        assert!(parse("<config>").is_err());
        assert!(parse("<other/>").unwrap_err().contains("not <config>"));
    }

    #[test]
    fn the_body_type_follows_the_installed_body() {
        // Bijin NPCs SE: UNP first, nothing else tells the options apart.
        let xml = r#"<config><moduleName>Bijin NPCs</moduleName><installSteps><installStep name="Select Body Type">
<optionalFileGroups><group name="Body Type" type="SelectExactlyOne"><plugins>
<plugin name="UNP Body"><files><folder source="unp" destination="" /></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
<plugin name="CBBE Body"><files><folder source="cbbe" destination="" /></files><typeDescriptor><type name="Optional"/></typeDescriptor></plugin>
</plugins></group></optionalFileGroups></installStep></installSteps></config>"#;
        let f = parse(xml).unwrap();
        let three_ba = |p: &str| p == "3BBB.esp";
        let o = f.resolve(&env(GOG_1179, &three_ba), &[]).unwrap();
        assert_eq!(selected(&o), ["CBBE Body"]);
        assert!(!o.steps[0].groups[0].ambiguous);
        assert!(o.chosen()[0].contains("matches the installed body"), "{:?}", o.chosen());
        // No body installed: still the first option, and said to be a guess.
        let o = f.resolve(&env(GOG_1179, &no_files), &[]).unwrap();
        assert_eq!(selected(&o), ["UNP Body"]);
        assert!(o.steps[0].groups[0].ambiguous);
    }

    #[test]
    fn finds_the_installer_in_a_wrapper_folder() {
        let t = tempfile::tempdir().unwrap();
        assert!(find(t.path()).is_none());
        let d = t.path().join("Mod FOMOD Installer").join("FOMod");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("moduleconfig.XML"), "<config/>").unwrap();
        let s = find(t.path()).unwrap();
        assert_eq!(s.base, t.path().join("Mod FOMOD Installer"));
    }

    /// Every installer on this machine's Skyrim downloads, when present.
    #[test]
    fn real_installers_parse() {
        let dir = std::env::var_os("LOOM_FOMOD_CORPUS").map(PathBuf::from);
        let Some(dir) = dir else { return };
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let f = load(&e.path()).unwrap_or_else(|err| panic!("{}: {err}", e.path().display()));
            f.resolve(&env(GOG_1179, &no_files), &[]).unwrap_or_else(|err| panic!("{}: {err}", e.path().display()));
        }
    }
}
