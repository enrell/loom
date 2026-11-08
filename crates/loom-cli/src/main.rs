//! `loom` — the Loom command line.
//!
//! Every command prints human-readable text, or JSON with `--json` (the
//! format agents and scripts should use). Errors exit with status 1; with
//! `--json` they print `{"error": "..."}`.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use loom_core::doctor::Severity;
use loom_core::launch::{LaunchOptions, Mode};
use loom_core::mods::InstallOptions;
use loom_core::{Error, Loom};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Parser)]
#[command(name = "loom", version, about = "Loom — a mod manager that never touches your game folder.")]
struct Cli {
    /// Print JSON instead of text (for scripts and agents).
    #[arg(long, global = true)]
    json: bool,
    /// Library folder (default: LOOM_HOME, or %LOCALAPPDATA%\Loom on Windows, ~/.local/share/Loom on Linux).
    #[arg(long, global = true, value_name = "DIR")]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Install, list and remove plugins (game support and tools).
    #[command(subcommand)]
    Plugin(PluginCmd),
    /// Browse and install reviewed plugins from the marketplace.
    #[command(subcommand)]
    Market(MarketCmd),
    /// Set up and manage games.
    #[command(subcommand)]
    Game(GameCmd),
    /// Profiles: independent mod lists per game.
    #[command(subcommand)]
    Profile(ProfileCmd),
    /// Install, order, enable and remove mods.
    #[command(subcommand, name = "mod")]
    Mod(ModCmd),
    /// The plugin-file load order (games that have one).
    #[command(subcommand)]
    Order(OrderCmd),
    /// Find problems in a game's setup, each with a suggested fix.
    Doctor { game: String },
    /// Start the game with the active profile's mods.
    Launch {
        game: String,
        /// Executable id from the game plugin (see `loom game info`).
        #[arg(long)]
        exe: Option<String>,
        /// mount (WinFsp on Windows, FUSE on Linux) or hook (openvfs injection, Windows only).
        #[arg(long)]
        mode: Option<String>,
        /// Stop the game after this many seconds and report its log findings.
        #[arg(long)]
        timeout: Option<u64>,
        /// Arguments passed to the game.
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// The archives in a game's downloads folder.
    #[command(subcommand)]
    Downloads(DownloadsCmd),
    /// Companion tools (translators, editors, patchers).
    #[command(subcommand)]
    Tool(ToolCmd),
    /// Files the game or tools wrote.
    #[command(subcommand)]
    Overwrite(OverwriteCmd),
    /// Start a game at a scene from its scene catalog (see `catalog_dirs`).
    #[command(subcommand)]
    Scenes(ScenesCmd),
    /// Download (and install) a Nexus Mods nxm:// link.
    Nxm {
        url: String,
        /// Only download into the game's downloads folder.
        #[arg(long)]
        no_install: bool,
    },
    /// Nexus Mods: search, file listings, downloads.
    #[command(subcommand)]
    Nexus(NexusCmd),
    /// Read or change settings (nexus_api_key, nexus_cookies, nexus_user_agent, openvfs_dir, launch_mode, marketplace, tool_paths, catalog_dirs, show_adult_images).
    #[command(subcommand)]
    Config(ConfigCmd),
    /// Connect AI coding agents (Claude Code, Codex, Cursor, …) to Loom: MCP server + skill.
    #[command(subcommand)]
    Agents(AgentsCmd),
    /// Run the MCP server on stdio (for AI agents).
    Mcp,
}

#[derive(Subcommand)]
enum PluginCmd {
    /// Install from a folder or an import path (`github.com/owner/repo[/dir][@version]`).
    Add {
        source: String,
    },
    Remove {
        id: String,
    },
    List,
    /// Check installed plugins against their recorded hashes.
    Verify,
    /// Validate a plugin folder (manifest + data-only rule) and print its hash.
    Check {
        dir: PathBuf,
    },
}

#[derive(Subcommand)]
enum MarketCmd {
    Search {
        query: Option<String>,
    },
    /// Install a plugin by import path or game id, at a reviewed version.
    Install {
        plugin: String,
        #[arg(long)]
        version: Option<String>,
    },
    /// Validate a marketplace folder (used by its CI).
    Validate {
        dir: PathBuf,
    },
}

#[derive(Subcommand)]
enum GameCmd {
    /// Games supported by installed plugins, and where they were found.
    List,
    /// Set up a game (detected, or at --path).
    Add {
        game: String,
        #[arg(long)]
        path: Option<PathBuf>,
    },
    Remove {
        game: String,
        /// Also delete its mods, profiles and downloads.
        #[arg(long)]
        purge: bool,
    },
    SetPath {
        game: String,
        path: PathBuf,
    },
    Info {
        game: String,
    },
}

#[derive(Subcommand)]
enum ProfileCmd {
    List {
        game: String,
    },
    New {
        game: String,
        name: String,
        /// Copy this profile instead of starting empty.
        #[arg(long)]
        from: Option<String>,
    },
    Switch {
        game: String,
        name: String,
    },
    Remove {
        game: String,
        name: String,
    },
}

#[derive(Subcommand)]
enum ModCmd {
    /// Mods in priority order (first wins).
    List {
        game: String,
    },
    /// Install an archive (.zip, .7z, .rar) or a folder. A FOMOD installer in
    /// it is answered by the game's version; `--choice` answers it differently.
    Install {
        game: String,
        source: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        replace: bool,
        /// A FOMOD answer: an option name, or "Group > Option" (repeatable).
        #[arg(long = "choice")]
        choices: Vec<String>,
        /// Ignore a FOMOD installer and lay the archive out by its folders.
        #[arg(long)]
        no_fomod: bool,
    },
    /// The questions of an archive's FOMOD installer and the answers that would be used.
    Fomod {
        game: String,
        /// Archive or folder.
        source: Option<PathBuf>,
        /// An installed mod, read from the archive it came from.
        #[arg(long = "mod")]
        mod_name: Option<String>,
        #[arg(long = "choice")]
        choices: Vec<String>,
    },
    /// Install a mod again from its archive (downloaded again if gone), keeping its place.
    Reinstall {
        game: String,
        name: String,
        #[arg(long = "choice")]
        choices: Vec<String>,
        #[arg(long)]
        no_fomod: bool,
    },
    /// The files of an installed mod.
    Files {
        game: String,
        name: String,
        /// A pattern like *.dll, or part of a path.
        #[arg(long)]
        filter: Option<String>,
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
    Remove {
        game: String,
        name: String,
    },
    Enable {
        game: String,
        name: String,
    },
    Disable {
        game: String,
        name: String,
    },
    /// Move to a priority (0 = highest).
    Move {
        game: String,
        name: String,
        index: usize,
    },
    Rename {
        game: String,
        from: String,
        to: String,
    },
    /// Files more than one enabled mod provides.
    Conflicts {
        game: String,
    },
}

#[derive(Subcommand)]
enum OrderCmd {
    List {
        game: String,
    },
    Enable {
        game: String,
        plugin: String,
    },
    Disable {
        game: String,
        plugin: String,
    },
    /// Move to a position (0 = loads first).
    Move {
        game: String,
        plugin: String,
        index: usize,
    },
    /// Masters first, every plugin after its masters.
    Sort {
        game: String,
    },
    /// Write the order where the game reads it (done on launch too).
    Deploy {
        game: String,
    },
}

#[derive(Subcommand)]
enum ToolCmd {
    List {
        game: String,
    },
    Run {
        game: String,
        tool: String,
        #[arg(long)]
        mode: Option<String>,
        #[arg(last = true)]
        args: Vec<String>,
    },
}

#[derive(Subcommand)]
enum ScenesCmd {
    /// The catalog's shortcuts and scenes, and the one applied now.
    List {
        game: String,
        /// Only entries with this tag.
        #[arg(long)]
        tag: Option<String>,
    },
    /// Make a new game start at a shortcut or scene (written to the "Generated - Scenes" mod).
    Apply { game: String, id: String },
    /// Remove the shortcut: the game starts as usual again.
    Clear { game: String },
}

#[derive(Subcommand)]
enum OverwriteCmd {
    /// Move the overwrite folder's files into a mod.
    ToMod { game: String, name: String },
}

#[derive(Subcommand)]
enum AgentsCmd {
    /// Known agents on Windows and in each WSL distribution: installed or not,
    /// and whether Loom is set up in each.
    List,
    /// Register Loom's MCP server (and skill) in agents, on Windows and in WSL.
    Setup {
        /// Agent ids (see `loom agents list`).
        ids: Vec<String>,
        /// Every installed agent, wherever it runs.
        #[arg(long)]
        all: bool,
        /// Only there: `windows`, `wsl` (every distribution) or a distribution's name.
        #[arg(long = "in")]
        location: Option<String>,
    },
    /// Remove Loom's MCP server and skill from an agent.
    Remove {
        id: String,
        /// Only there: `windows`, `wsl` or a distribution's name.
        #[arg(long = "in")]
        location: Option<String>,
    },
    /// Write the Loom skill folder (<dir>/loom/SKILL.md), e.g. to upload elsewhere.
    Skill { dir: PathBuf },
}

#[derive(Subcommand)]
enum ConfigCmd {
    Get { key: Option<String> },
    Set { key: String, value: String },
}

#[derive(Subcommand)]
enum NexusCmd {
    /// Whether Nexus Mods downloads are ready (API key or captured session).
    Status,
    /// Sign in to Nexus Mods in a real browser and save the session, so
    /// downloads work without the desktop app. When an account is already
    /// saved, refreshes Cloudflare's clearance instead, and opens the sign-in
    /// form only if that account is signed out.
    Login {
        /// How long to wait for you to sign in.
        #[arg(long, default_value_t = 360)]
        timeout: u64,
        /// A browser to use instead of looking for Edge or Chrome.
        #[arg(long)]
        browser: Option<PathBuf>,
        /// Leave the browser open afterwards, to sign in again in that window.
        #[arg(long)]
        keep_open: bool,
        /// Open the sign-in form even when an account is already saved.
        #[arg(long)]
        force: bool,
    },
    /// Refresh Cloudflare's clearance with the saved Nexus account. Does not
    /// open the sign-in form; use `nexus login` when that account is signed out.
    Renew {
        /// How long to wait if Cloudflare shows a check.
        #[arg(long, default_value_t = 90)]
        timeout: u64,
        /// A browser to use instead of looking for Edge or Chrome.
        #[arg(long)]
        browser: Option<PathBuf>,
        /// Leave the browser open afterwards.
        #[arg(long)]
        keep_open: bool,
    },
    /// Search a game's mods on Nexus Mods, best-endorsed first.
    Search {
        game: String,
        /// Search text (empty lists the game's most endorsed mods).
        query: Vec<String>,
        #[arg(long, default_value_t = 10)]
        count: usize,
        /// Only mods in this category ("Armour", "Patches", …).
        #[arg(long)]
        category: Option<String>,
        /// Only mods with at least this many downloads.
        #[arg(long)]
        min_downloads: Option<u64>,
        /// Only mods with at least this many endorsements.
        #[arg(long)]
        min_endorsements: Option<u64>,
        /// Only mods updated in the last N days.
        #[arg(long)]
        updated: Option<u64>,
        /// Only mods in this language ("English").
        #[arg(long)]
        language: Option<String>,
        /// Only mods with an update file.
        #[arg(long)]
        updates: bool,
        /// How to order: endorsements, relevance, downloads, updated, created, name.
        #[arg(long, default_value = "endorsements")]
        sort: String,
        /// Leave adult content out.
        #[arg(long)]
        no_adult: bool,
    },
    /// A Nexus mod's files, old builds included, rated against the game's version.
    Files {
        game: String,
        mod_id: u64,
        /// Only current files; old builds are where earlier game versions live.
        #[arg(long)]
        current: bool,
    },
    /// Install several mods from a JSON file: [{"mod_id": 266, "expect": "Unofficial Skyrim Special Edition Patch"}, …].
    InstallMany { game: String, file: PathBuf },
    /// Structured details of a Nexus mod (README/description, requirements, tags and files).
    /// Pass `<url>` or `<game> <mod_id>`.
    Info {
        /// Nexus mod URL or game id.
        target: String,
        /// Nexus mod id (when target is a game id).
        mod_id: Option<u64>,
    },
    /// Download (and install) a mod from Nexus Mods.
    /// Pass `<url> [file_id]` or `<game> <mod_id> [file_id]`.
    Download {
        /// Nexus mod URL, nxm:// link, or game id.
        target: String,
        /// Mod id (when target is a game id) or file id (when target is a URL).
        id: Option<u64>,
        /// File id (when target is a game id; default: the mod's newest main file).
        file_id: Option<u64>,
        /// Only download into the game's downloads folder.
        #[arg(long)]
        no_install: bool,
        /// The mod's name; refuse the download if the page title does not contain it.
        #[arg(long)]
        expect: Option<String>,
        /// A FOMOD answer: an option name, or "Group > Option" (repeatable).
        #[arg(long = "choice")]
        choices: Vec<String>,
        /// Ignore a FOMOD installer.
        #[arg(long)]
        no_fomod: bool,
    },
}

#[derive(Subcommand)]
enum DownloadsCmd {
    /// Archives, largest first, with the mods installed from each.
    List { game: String },
    /// Delete every archive (mods stay installed).
    Clean { game: String },
    /// Where the library's disk space goes: mods, downloads, overwrite.
    Usage { game: String },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if matches!(cli.command, Command::Mcp) {
        let loom = match open(cli.home.as_ref()) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::FAILURE;
            }
        };
        return match loom_mcp::serve_stdio(&loom) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        };
    }
    let json = cli.json;
    match run(cli) {
        Ok(out) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&out.json).expect("json"));
            } else if !out.text.is_empty() {
                println!("{}", out.text.trim_end());
            }
            if out.failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
        }
        Err(e) => {
            if json {
                println!("{}", json!({ "error": e.to_string() }));
            } else {
                eprintln!("error: {e}");
            }
            ExitCode::FAILURE
        }
    }
}

fn open(home: Option<&PathBuf>) -> loom_core::Result<Loom> {
    match home {
        Some(h) => Loom::open(h),
        None => Loom::open_default(),
    }
}

/// A command's result: JSON for `--json`, text otherwise.
struct Out {
    json: Value,
    text: String,
    failed: bool,
}

impl Out {
    fn new(value: impl Serialize, text: impl Into<String>) -> Self {
        Self { json: serde_json::to_value(value).expect("serializable"), text: text.into(), failed: false }
    }
    fn ok(text: impl Into<String>) -> Self {
        let text = text.into();
        Self { json: json!({ "ok": true, "message": text }), text, failed: false }
    }
}

fn mode(s: Option<&String>) -> loom_core::Result<Option<Mode>> {
    s.map(|m| m.parse()).transpose()
}

fn mb(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let mb = bytes as f64 / 1_048_576.0;
    if mb >= 1024.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{mb:.1} MB") }
}

/// `117682` → `118k`.
fn human(n: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let f = n as f64;
    if n >= 1_000_000 {
        format!("{:.1}M", f / 1_000_000.0)
    } else if n >= 10_000 {
        format!("{:.0}k", f / 1_000.0)
    } else {
        n.to_string()
    }
}

#[allow(clippy::too_many_lines)]
fn run(cli: Cli) -> loom_core::Result<Out> {
    let mut loom = open(cli.home.as_ref())?;
    Ok(match cli.command {
        Command::Mcp => unreachable!("handled in main"),

        Command::Plugin(cmd) => match cmd {
            PluginCmd::Add { source } => {
                let p = if PathBuf::from(&source).is_dir() {
                    loom.plugins.install_dir(&PathBuf::from(&source))?
                } else {
                    loom.plugins.install_remote(&source, None)?
                };
                let text = format!("installed {} {} ({})", p.lock.id, p.manifest.plugin.version, p.lock.sum);
                Out::new(&p.lock, text)
            }
            PluginCmd::Remove { id } => {
                if !loom.plugins.remove(&id)? {
                    return Err(Error::invalid(format!("plugin {id} is not installed")));
                }
                Out::ok(format!("removed {id} (game data is kept; re-adding the plugin restores it)"))
            }
            PluginCmd::List => {
                let list = loom.plugins.list()?;
                let text = if list.is_empty() {
                    "no plugins installed — try `loom market search`".to_owned()
                } else {
                    list.iter()
                        .map(|p| {
                            let what = p.manifest.game.as_ref().map_or_else(
                                || format!("{} tools", p.manifest.tools.len()),
                                |g| format!("game {}", g.id),
                            );
                            format!("{}  {}  ({what})", p.lock.id, p.manifest.plugin.version)
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                Out::new(list.iter().map(|p| &p.lock).collect::<Vec<_>>(), text)
            }
            PluginCmd::Verify => {
                let changed = loom.plugins.verify()?;
                let text = if changed.is_empty() {
                    "all plugins match their recorded hashes".into()
                } else {
                    format!("modified: {}", changed.join(", "))
                };
                Out { failed: !changed.is_empty(), ..Out::new(json!({ "modified": changed }), text) }
            }
            PluginCmd::Check { dir } => {
                let m = loom_core::plugin::Manifest::load_dir(&dir)?;
                loom_core::plugins::check_data_only(&dir)?;
                let sum = loom_core::plugins::content_sum(&dir)?;
                Out::new(
                    json!({ "id": m.plugin.id, "version": m.plugin.version, "sum": sum }),
                    format!("{} {} is valid\nsum: {sum}", m.plugin.id, m.plugin.version),
                )
            }
        },

        Command::Market(cmd) => match cmd {
            MarketCmd::Search { query } => {
                let found = loom.search_marketplace(query.as_deref().unwrap_or(""))?;
                let text = found
                    .iter()
                    .map(|e| {
                        format!(
                            "{:<28} {}  [{}]  {}",
                            e.games.join(","),
                            e.id,
                            e.latest().map_or("-", |v| v.version.as_str()),
                            e.name
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Out::new(&found, if text.is_empty() { "nothing found".into() } else { text })
            }
            MarketCmd::Install { plugin, version } => {
                let p = loom.install_from_marketplace(&plugin, version.as_deref())?;
                Out::new(
                    &p.lock,
                    format!("installed {} {} (verified {})", p.lock.id, p.manifest.plugin.version, p.lock.sum),
                )
            }
            MarketCmd::Validate { dir } => {
                let entries = loom_core::marketplace::read_dir(&dir)?;
                Out::new(json!({ "entries": entries.len() }), format!("{} entries, all valid", entries.len()))
            }
        },

        Command::Game(cmd) => match cmd {
            GameCmd::List => {
                let games = loom.available_games()?;
                let text = games
                    .iter()
                    .map(|g| {
                        let state = if g.set_up {
                            "set up".to_owned()
                        } else if let Some(c) = g.found.first() {
                            format!("found ({}) {}", c.source, c.path.display())
                        } else {
                            "not found".into()
                        };
                        format!("{:<22} {:<40} {state}", g.id, g.name)
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Out::new(
                    &games,
                    if text.is_empty() {
                        "no game plugins installed — try `loom market search`".into()
                    } else {
                        text
                    },
                )
            }
            GameCmd::Add { game, path } => {
                let g = loom.add_game(&game, path.as_deref())?;
                Out::new(&g.instance, format!("set up {} at {}", g.spec().name, g.root().display()))
            }
            GameCmd::Remove { game, purge } => {
                loom.remove_game(&game, purge)?;
                Out::ok(if purge {
                    format!("removed {game} and its data")
                } else {
                    format!("forgot {game} (mods and profiles kept)")
                })
            }
            GameCmd::SetPath { game, path } => {
                loom.set_game_path(&game, &path)?;
                Out::ok(format!("{game} now points at {}", path.display()))
            }
            GameCmd::Info { game } => {
                let g = loom.game(&game)?;
                let spec = g.spec();
                let mode = g.launch_mode(None);
                let info = json!({
                    "id": g.id(), "name": spec.name, "path": g.root(), "profile": g.active_profile(),
                    "plugin": g.plugin.lock.id, "plugin_version": g.plugin.manifest.plugin.version,
                    "nexus_domain": spec.nexus_domain, "executables": spec.executables,
                    "runtime": g.runtime(), "load_order": spec.load_order.is_some(), "launch_mode": mode,
                });
                let exes = spec
                    .executables
                    .iter()
                    .map(|e| format!("  {:<12} {}{}", e.id, e.path, if e.default { " (default)" } else { "" }))
                    .collect::<Vec<_>>()
                    .join("\n");
                let text = format!(
                    "{} ({})\n  folder:  {}\n  version: {}\n  profile: {}\n  plugin:  {} {}\n  launch:  {mode:?}\nexecutables:\n{exes}",
                    spec.name,
                    g.id(),
                    g.root().display(),
                    g.runtime().describe(),
                    g.active_profile(),
                    g.plugin.lock.id,
                    g.plugin.manifest.plugin.version
                );
                Out::new(info, text)
            }
        },

        Command::Profile(cmd) => match cmd {
            ProfileCmd::List { game } => {
                let g = loom.game(&game)?;
                let list = g.profiles()?;
                let text = list
                    .iter()
                    .map(|p| format!("{} {p}", if p == g.active_profile() { "*" } else { " " }))
                    .collect::<Vec<_>>()
                    .join("\n");
                Out::new(json!({ "active": g.active_profile(), "profiles": list }), text)
            }
            ProfileCmd::New { game, name, from } => {
                loom.game(&game)?.create_profile(&name, from.as_deref())?;
                Out::ok(format!("created profile {name}"))
            }
            ProfileCmd::Switch { game, name } => {
                loom.game(&game)?.switch_profile(&name)?;
                Out::ok(format!("{game} now uses profile {name}"))
            }
            ProfileCmd::Remove { game, name } => {
                loom.game(&game)?.remove_profile(&name)?;
                Out::ok(format!("removed profile {name}"))
            }
        },

        Command::Mod(cmd) => match cmd {
            ModCmd::List { game } => {
                let mods = loom.game(&game)?.mods()?;
                let text = mods
                    .iter()
                    .map(|m| {
                        format!(
                            "{:>3}. [{}] {}  ({} files, {}){}",
                            m.priority,
                            if m.enabled { "x" } else { " " },
                            m.name,
                            m.files,
                            mb(m.bytes),
                            if m.missing { "  MISSING" } else { "" }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Out::new(&mods, if text.is_empty() { "no mods installed".into() } else { text })
            }
            ModCmd::Install { game, source, name, replace, choices, no_fomod } => {
                let r = loom.game(&game)?.install_mod(
                    &source,
                    &InstallOptions { name, replace, choices, no_fomod, ..InstallOptions::default() },
                )?;
                Out::new(&r, install_text(&r))
            }
            ModCmd::Fomod { game, source, mod_name, choices } => {
                let g = loom.game(&game)?;
                let outcome = match (&source, &mod_name) {
                    (Some(s), _) => g.fomod_options(s, &choices)?,
                    (None, Some(m)) => loom.fomod_options_for_mod(&game, m, &choices, &mut |_, _| {})?,
                    (None, None) => return Err(Error::invalid("pass an archive or folder, or --mod <installed mod>")),
                };
                match outcome {
                    None => Out::new(json!({ "installer": false }), "no FOMOD installer in it"),
                    Some(o) => {
                        let mut lines = vec![format!("FOMOD installer: {}", o.name)];
                        for s in &o.steps {
                            lines.push(format!("step {:?}", s.name));
                            for gr in &s.groups {
                                lines.push(format!(
                                    "  group {:?} ({:?}){}",
                                    gr.name,
                                    gr.kind,
                                    if gr.ambiguous {
                                        "  — nothing tells the options apart; the first is used"
                                    } else {
                                        ""
                                    }
                                ));
                                for opt in &gr.options {
                                    let why = opt.why.as_ref().map(|w| format!("  [{w}]")).unwrap_or_default();
                                    lines.push(format!(
                                        "    [{}] {}  ({:?}){why}",
                                        if opt.selected { "x" } else { " " },
                                        opt.name,
                                        opt.kind
                                    ));
                                }
                            }
                        }
                        Out::new(
                            json!({ "installer": true, "name": o.name, "steps": o.steps, "unused_choices": o.unused_choices }),
                            lines.join("\n"),
                        )
                    }
                }
            }
            ModCmd::Reinstall { game, name, choices, no_fomod } => {
                let r = loom.reinstall_mod(&game, &name, &choices, no_fomod, &mut |_, _| {})?;
                Out::new(&r, install_text(&r))
            }
            ModCmd::Files { game, name, filter, limit } => {
                let f = loom.game(&game)?.mod_files(&name, filter.as_deref(), limit)?;
                let mut text = f.files.join("\n");
                if f.total > f.files.len() {
                    let _ = write!(text, "\n… {} more", f.total - f.files.len());
                }
                Out::new(&f, if f.files.is_empty() { "no files".into() } else { text })
            }
            ModCmd::Remove { game, name } => {
                loom.game(&game)?.remove_mod(&name)?;
                Out::ok(format!("removed {name}"))
            }
            ModCmd::Enable { game, name } => {
                loom.game(&game)?.set_mod_enabled(&name, true)?;
                Out::ok(format!("enabled {name}"))
            }
            ModCmd::Disable { game, name } => {
                loom.game(&game)?.set_mod_enabled(&name, false)?;
                Out::ok(format!("disabled {name}"))
            }
            ModCmd::Move { game, name, index } => {
                loom.game(&game)?.move_mod(&name, index)?;
                Out::ok(format!("moved {name} to {index}"))
            }
            ModCmd::Rename { game, from, to } => {
                loom.game(&game)?.rename_mod(&from, &to)?;
                Out::ok(format!("renamed {from} to {to}"))
            }
            ModCmd::Conflicts { game } => {
                let c = loom.game(&game)?.conflicts()?;
                let text = c
                    .iter()
                    .map(|c| format!("{}: {} over {}", c.path, c.winner, c.losers.join(", ")))
                    .collect::<Vec<_>>()
                    .join("\n");
                Out::new(
                    &c,
                    if text.is_empty() {
                        "no conflicts".into()
                    } else {
                        format!("{text}\n{} conflicting file(s)", c.len())
                    },
                )
            }
        },

        Command::Order(cmd) => {
            let fmt = |order: &[loom_core::loadorder::PluginEntry]| {
                order
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let flags = [(p.is_master, "M"), (p.is_light, "L"), (p.implicit, "I")]
                            .iter()
                            .filter(|f| f.0)
                            .map(|f| f.1)
                            .collect::<String>();
                        format!(
                            "{i:>3}. [{}] {:<44} {:<3} {}",
                            if p.active { "x" } else { " " },
                            p.name,
                            flags,
                            p.provider
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            match cmd {
                OrderCmd::List { game } => {
                    let o = loom.game(&game)?.load_order()?;
                    let t = fmt(&o);
                    Out::new(&o, t)
                }
                OrderCmd::Enable { game, plugin } => {
                    loom.game(&game)?.set_plugin_active(&plugin, true)?;
                    Out::ok(format!("enabled {plugin}"))
                }
                OrderCmd::Disable { game, plugin } => {
                    loom.game(&game)?.set_plugin_active(&plugin, false)?;
                    Out::ok(format!("disabled {plugin}"))
                }
                OrderCmd::Move { game, plugin, index } => {
                    loom.game(&game)?.move_plugin(&plugin, index)?;
                    Out::ok(format!("moved {plugin} to {index}"))
                }
                OrderCmd::Sort { game } => {
                    let o = loom.game(&game)?.sort_load_order()?;
                    let t = fmt(&o);
                    Out::new(&o, t)
                }
                OrderCmd::Deploy { game } => {
                    let files = loom.game(&game)?.deploy_load_order()?;
                    Out::new(
                        &files,
                        files.iter().map(|f| format!("wrote {}", f.display())).collect::<Vec<_>>().join("\n"),
                    )
                }
            }
        }

        Command::Doctor { game } => {
            let problems = loom.game(&game)?.doctor();
            let errors = problems.iter().filter(|p| p.severity == Severity::Error).count();
            let text = if problems.is_empty() {
                "no problems found".to_owned()
            } else {
                problems
                    .iter()
                    .map(|p| {
                        let fix = p.fix.as_ref().map(|f| format!("\n      fix: {f}")).unwrap_or_default();
                        format!("{:<7} [{}] {}{fix}", format!("{:?}", p.severity).to_lowercase(), p.code, p.message)
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            Out { failed: errors > 0, ..Out::new(&problems, text) }
        }

        Command::Launch { game, exe, mode: m, timeout, args } => {
            let g = loom.game(&game)?;
            let r = g.launch(&LaunchOptions {
                exe,
                args,
                mode: mode(m.as_ref())?,
                timeout: timeout.map(std::time::Duration::from_secs),
            })?;
            let mut text = format!(
                "{} {} ({:?} mode); {} new file(s) captured in the overwrite folder",
                r.program.display(),
                if r.timed_out {
                    "was stopped at the timeout".to_owned()
                } else {
                    format!("exited with {}", r.exit_code.map_or("no code".into(), |c| c.to_string()))
                },
                r.mode,
                r.captured
            );
            for log in &r.logs {
                let _ = write!(text, "\n{} ({} bytes)", log.path.display(), log.bytes);
                for f in &log.findings {
                    let _ = write!(text, "\n  ! {f}");
                }
            }
            Out::new(&r, text)
        }

        Command::Downloads(cmd) => match cmd {
            DownloadsCmd::List { game } => {
                let d = loom.game(&game)?.downloads()?;
                let text = d
                    .iter()
                    .map(|e| {
                        let used = if e.used_by.is_empty() {
                            String::new()
                        } else {
                            format!("  ← {}", e.used_by.join(", "))
                        };
                        format!("{:>9}  {}{used}", mb(e.bytes), e.file)
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Out::new(&d, if text.is_empty() { "no downloads".into() } else { text })
            }
            DownloadsCmd::Clean { game } => {
                let c = loom.game(&game)?.clean_downloads()?;
                Out::new(&c, format!("removed {} archive(s), freeing {}", c.removed, mb(c.bytes)))
            }
            DownloadsCmd::Usage { game } => {
                let u = loom.game(&game)?.disk_usage()?;
                let mut text = format!(
                    "{:>9}  mods\n{:>9}  downloads ({} archive(s); `loom downloads clean` frees them)\n{:>9}  overwrite",
                    mb(u.mods),
                    mb(u.downloads),
                    u.download_files,
                    mb(u.overwrite)
                );
                if let Some(free) = u.free {
                    let _ = write!(text, "\n{:>9}  free on the drive", mb(free));
                }
                Out::new(&u, text)
            }
        },

        Command::Tool(cmd) => match cmd {
            ToolCmd::List { game } => {
                let tools = loom.game(&game)?.tools()?;
                let text = tools
                    .iter()
                    .map(|t| {
                        format!(
                            "{:<14} {:<28} {}",
                            t.id,
                            t.name,
                            t.found.as_ref().map_or_else(|| "not found".into(), |p| p.display().to_string())
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Out::new(&tools, if text.is_empty() { "no tools declared for this game".into() } else { text })
            }
            ToolCmd::Run { game, tool, mode: m, args } => {
                let r = loom.game(&game)?.run_tool(&tool, &args, mode(m.as_ref())?)?;
                let text = format!(
                    "{} finished; output in {}",
                    r.tool,
                    r.output_mod.as_deref().unwrap_or("the overwrite folder")
                );
                Out::new(&r, text)
            }
        },

        Command::Scenes(cmd) => match cmd {
            ScenesCmd::List { game, tag } => {
                let s = loom.game(&game)?.scenes(tag.as_deref())?;
                Out::new(&s, scenes_text(&s))
            }
            ScenesCmd::Apply { game, id } => {
                let r = loom.game(&game)?.apply_scene(&id)?;
                let mut lines = vec![
                    format!("{}: a new game starts at {} ({} is enabled)", r.id, r.label, r.output_mod),
                    r.next.clone(),
                ];
                lines.extend(r.warnings.iter().map(|w| format!("  ! {w}")));
                Out::new(&r, lines.join("\n"))
            }
            ScenesCmd::Clear { game } => {
                let c = loom.game(&game)?.clear_scene()?;
                let text = c.output_mod.as_ref().map_or_else(
                    || "no scene shortcut was applied".to_owned(),
                    |m| format!("removed {m}: the game starts as usual"),
                );
                Out::new(&c, text)
            }
        },

        Command::Overwrite(OverwriteCmd::ToMod { game, name }) => {
            let n = loom.game(&game)?.overwrite_to_mod(&name)?;
            Out::new(json!({ "moved": n, "mod": name }), format!("moved {n} file(s) into {name}"))
        }

        Command::Nxm { url, no_install } => {
            let json_mode = cli.json;
            let mut last = 0u64;
            let r = loom.handle_nxm(&url, !no_install, &mut |done, total| {
                if !json_mode && done - last > 8 * 1_048_576 {
                    last = done;
                    eprintln!("  {} / {}", mb(done), total.map_or("?".into(), mb));
                }
            })?;
            let text = match &r.installed {
                Some(i) => format!("downloaded {} and installed {}", r.archive.display(), i.name),
                None => format!("downloaded {}", r.archive.display()),
            };
            Out::new(&r, text)
        }

        Command::Nexus(cmd) => match cmd {
            NexusCmd::Status => {
                let s = loom.nexus_status()?;
                let who = s.user.as_ref().map_or(String::new(), |u| {
                    format!(" — {} ({})", u.name, if u.is_premium { "premium" } else { "free" })
                });
                let mut lines = vec![match s.mode.as_str() {
                    "api-key" => format!("Nexus downloads: API key{who}"),
                    "session" => "Nexus downloads: captured browser session".into(),
                    _ => "Nexus downloads are not set up".into(),
                }];
                lines.extend(s.problem.clone());
                Out::new(&s, lines.join("\n"))
            }
            NexusCmd::Login { timeout, browser, keep_open, force } => {
                let opts = loom_core::nexus::login::Options {
                    timeout: std::time::Duration::from_secs(timeout),
                    browser,
                    keep_open,
                    force,
                };
                let done = loom.nexus_login(&opts)?;
                let mut lines = vec![if done.renewed {
                    format!(
                        "refreshed the Cloudflare clearance; the saved account was still signed in ({} cookies: {})",
                        done.names.len(),
                        done.names.join(", ")
                    )
                } else {
                    format!("signed in: {} cookies saved ({})", done.names.len(), done.names.join(", "))
                }];
                if done.delegated {
                    lines.push("the Windows build did the sign-in; Loom shares its library".into());
                }
                lines.push(if done.live {
                    "verified: the session passes Cloudflare right now".to_owned()
                } else {
                    "warning: Cloudflare did not accept the session just now. Downloads to \
                     www.nexusmods.com may be refused — try again, or use a Premium API key \
                     (`loom config set nexus_api_key <key>`)."
                        .to_owned()
                });
                if !done.has_clearance {
                    lines.push(
                        "note: no cf_clearance cookie. That is normal here: Cloudflare only issues \
                         one when it challenges, and it did not challenge this browser."
                            .to_owned(),
                    );
                }
                Out::new(&done, lines.join("\n"))
            }
            NexusCmd::Renew { timeout, browser, keep_open } => {
                let opts = loom_core::nexus::login::Options {
                    timeout: std::time::Duration::from_secs(timeout),
                    browser,
                    keep_open,
                    force: false,
                };
                let done = loom.nexus_renew(&opts)?;
                let mut lines = vec![format!(
                    "refreshed the Cloudflare clearance; the saved account was still signed in ({} cookies: {})",
                    done.names.len(),
                    done.names.join(", ")
                )];
                if done.delegated {
                    lines.push("the Windows build did the renewal; Loom shares its library".into());
                }
                lines.push(if done.live {
                    "verified: the session passes Cloudflare right now".to_owned()
                } else {
                    "warning: Cloudflare did not accept the renewed session. Downloads to \
                     www.nexusmods.com may be refused — try `loom nexus login`."
                        .to_owned()
                });
                Out::new(&done, lines.join("\n"))
            }
            NexusCmd::Search {
                game,
                query,
                count,
                category,
                min_downloads,
                min_endorsements,
                updated,
                language,
                updates,
                sort,
                no_adult,
            } => {
                let query = query.join(" ");
                let filter = loom_core::nexus::SearchFilter {
                    query: Some(query.clone()),
                    category,
                    adult: if no_adult { Some(false) } else { None },
                    min_downloads,
                    min_endorsements,
                    updated_after: updated.map(|d| {
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs() as i64;
                        (now - d as i64 * 86400).max(0)
                    }),
                    created_after: None,
                    language,
                    has_updates: if updates { Some(true) } else { None },
                    sort: match sort.as_str() {
                        "relevance" => loom_core::nexus::SearchSort::Relevance,
                        "downloads" => loom_core::nexus::SearchSort::Downloads,
                        "updated" => loom_core::nexus::SearchSort::Updated,
                        "created" => loom_core::nexus::SearchSort::Created,
                        "name" => loom_core::nexus::SearchSort::Name,
                        _ => loom_core::nexus::SearchSort::Endorsements,
                    },
                    offset: None,
                };
                let found = loom.nexus_search_filtered(&game, &filter, count)?;
                let text = if found.mods.is_empty() {
                    format!("no mods match {query:?} in {game}")
                } else {
                    let mut lines = vec![format!("{} matches", found.total)];
                    for m in &found.mods {
                        lines.push(format!(
                            "  {:<8} {} ({}) — {} endorsements, {} downloads",
                            m.mod_id,
                            m.name,
                            m.version.as_deref().unwrap_or("?"),
                            human(m.endorsements),
                            human(m.downloads)
                        ));
                    }
                    lines.join("\n")
                };
                Out::new(&found, text)
            }
            NexusCmd::Files { game, mod_id, current } => {
                let m = loom.nexus_file_list(&game, mod_id, !current)?;
                let mut lines = vec![format!(
                    "{} ({}) — mod {mod_id}; game {}",
                    m.mod_info.name,
                    m.mod_info.version.as_deref().unwrap_or("?"),
                    m.runtime.describe()
                )];
                for f in &m.files {
                    let mark = match f.fit.as_ref().map(|x| x.verdict) {
                        Some(loom_core::runtime::Verdict::Match) => "fits",
                        Some(loom_core::runtime::Verdict::Mismatch) => "not for this game",
                        _ => "",
                    };
                    lines.push(format!(
                        "{} {:<8} {:<9} {} {} {}",
                        if m.recommended == Some(f.file_id) { "→" } else { " " },
                        f.file_id,
                        f.category,
                        f.name,
                        f.size.map_or(String::new(), mb),
                        mark
                    ));
                }
                if let Some(note) = &m.recommended_note {
                    lines.push(format!("  note: {note}"));
                }
                if m.hidden > 0 {
                    lines.push(format!("  ({} old/archived file(s) hidden; drop --current to see them)", m.hidden));
                }
                Out::new(&m, lines.join("\n"))
            }
            NexusCmd::InstallMany { game, file } => {
                let text = std::fs::read_to_string(&file)
                    .map_err(|e| Error::invalid(format!("reading {}: {e}", file.display())))?;
                let items: Vec<Value> = serde_json::from_str(&text)
                    .map_err(|e| Error::invalid(format!("{} is not a JSON list: {e}", file.display())))?;
                let requests = items
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        Ok(loom_core::nexus::InstallRequest {
                            mod_id: v
                                .get("mod_id")
                                .and_then(Value::as_u64)
                                .ok_or_else(|| Error::invalid(format!("item {i} needs an integer mod_id")))?,
                            file_id: v.get("file_id").and_then(Value::as_u64),
                            expect: v.get("expect").and_then(Value::as_str).map(String::from),
                            choices: v
                                .get("choices")
                                .and_then(Value::as_array)
                                .map(|a| a.iter().filter_map(|c| c.as_str().map(String::from)).collect())
                                .unwrap_or_default(),
                        })
                    })
                    .collect::<loom_core::Result<Vec<_>>>()?;
                let json_mode = cli.json;
                let results = loom.nexus_install_many(&game, &requests, &mut |id, done, total| {
                    if !json_mode && done == total.unwrap_or(u64::MAX) {
                        eprintln!("  downloaded mod {id} ({})", mb(done));
                    }
                })?;
                let failed = results.iter().filter(|r| r.status != "installed").count();
                let text = results
                    .iter()
                    .map(|r| match (&r.installed, &r.error) {
                        (Some(i), _) => {
                            let mut line = format!("installed  {:<8} {} ({} files)", r.mod_id, i.name, i.files);
                            for d in &r.dependencies {
                                line.push_str("\n           ");
                                line.push_str(&d.message);
                            }
                            line
                        }
                        (None, e) => format!("{:<10} {:<8} {}", r.status, r.mod_id, e.as_deref().unwrap_or("")),
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Out { failed: failed > 0, ..Out::new(&results, text) }
            }
            NexusCmd::Info { target, mod_id } => {
                let m = match mod_id {
                    Some(id) => loom.nexus_mod(&target, id)?,
                    None => loom.nexus_mod_by_url(&target)?,
                };
                let mut lines = vec![format!(
                    "{} ({}) — mod {}, {} files\n  url: {}",
                    m.mod_info.summary.name,
                    m.mod_info.summary.version.as_deref().unwrap_or("?"),
                    m.mod_info.summary.mod_id,
                    m.files.len(),
                    m.mod_info.summary.url,
                )];
                if !m.mod_info.requirements.is_empty() {
                    lines.push("requirements:".into());
                    for r in &m.mod_info.requirements {
                        let id = r.mod_id.map_or_else(|| "ext".into(), |i| i.to_string());
                        lines.push(format!("  [{id}] {}", r.name));
                    }
                }
                if !m.mod_info.description.is_empty() {
                    lines.push(format!("\n{}", m.mod_info.description));
                }
                Out::new(&m, lines.join("\n"))
            }
            NexusCmd::Download { target, id, file_id, no_install, expect, choices, no_fomod } => {
                let opts = loom_core::nexus::DownloadOptions { install: !no_install, choices, no_fomod, expect };
                let json_mode = cli.json;
                let mut last = 0u64;
                let mut progress = |done: u64, total: Option<u64>| {
                    if !json_mode && done - last > 8 * 1_048_576 {
                        last = done;
                        eprintln!("  {} / {}", mb(done), total.map_or("?".into(), mb));
                    }
                };
                let is_url = target.contains("://")
                    || target.starts_with("nexusmods.com/")
                    || target.starts_with("www.nexusmods.com/");
                let r = if is_url {
                    loom.nexus_download_url_with(&target, id.or(file_id), &opts, &mut progress)?
                } else {
                    let mod_id =
                        id.ok_or_else(|| Error::invalid("missing <mod_id> (pass `<game> <mod_id>` or a mod URL)"))?;
                    loom.nexus_download_with(&target, mod_id, file_id, &opts, &mut progress)?
                };
                let mut text = match &r.installed {
                    Some(i) => format!("downloaded {} and installed {} ({})", r.archive.display(), i.name, r.via),
                    None => format!("downloaded {} ({})", r.archive.display(), r.via),
                };
                for d in &r.dependencies {
                    text.push_str("\n  ");
                    text.push_str(&d.message);
                }
                Out::new(&r, text)
            }
        },

        Command::Agents(cmd) => {
            use loom_core::agents::{self, McpCommand};
            match cmd {
                AgentsCmd::List => {
                    let mut list = Vec::new();
                    for env in agents::environments(None)? {
                        list.extend(agents::list(&env));
                    }
                    let places: std::collections::BTreeSet<&str> = list.iter().map(|a| a.location.as_str()).collect();
                    let several = places.len() > 1;
                    let mut lines = Vec::new();
                    let mut current = "";
                    for a in &list {
                        if several && a.location != current {
                            current = &a.location;
                            lines.push(format!("{current}:"));
                        }
                        let state = if !a.installed {
                            format!("not installed — {}", a.install)
                        } else if a.mcp {
                            format!("set up{}", if a.skill == Some(false) { " (skill missing)" } else { "" })
                        } else {
                            "installed, not set up".into()
                        };
                        lines.push(format!("{}{:<15} {:<20} {state}", if several { "  " } else { "" }, a.id, a.name));
                    }
                    Out::new(&list, lines.join("\n"))
                }
                AgentsCmd::Setup { ids, all, location } => {
                    if ids.is_empty() && !all {
                        return Err(Error::invalid("name agents to set up (see `loom agents list`) or pass --all"));
                    }
                    let exe = std::env::current_exe()
                        .map_err(|e| Error::Io { context: "finding loom.exe".into(), source: e })?;
                    let mcp = McpCommand::for_exe(agents::mcp_exe(&exe), loom.home());
                    let mut reports = Vec::new();
                    let mut lines = Vec::new();
                    for env in agents::environments(location.as_deref())? {
                        let status = agents::list(&env);
                        let installed = |id: &str| status.iter().any(|a| a.id == id && a.installed);
                        // Agents named outright are set up on this machine as before; in
                        // WSL only where they are installed, unless that place was asked for.
                        let targets: Vec<String> = if all {
                            status.iter().filter(|a| a.installed).map(|a| a.id.to_owned()).collect()
                        } else {
                            ids.iter()
                                .filter(|id| env.wsl.is_none() || location.is_some() || installed(id))
                                .cloned()
                                .collect()
                        };
                        for id in targets {
                            let r = agents::setup(&env, &id, &mcp)?;
                            lines.push(format!(
                                "{}: {id}: MCP server registered in {}{}",
                                r.location,
                                r.config_path.display(),
                                r.skill_path
                                    .as_ref()
                                    .map(|p| format!("; skill in {}", p.display()))
                                    .unwrap_or_default()
                            ));
                            reports.push(r);
                        }
                    }
                    if reports.is_empty() {
                        return Err(Error::invalid(
                            "none of those agents is installed here or in WSL (see `loom agents list`)",
                        ));
                    }
                    lines.push("Restart the agents to pick up Loom.".into());
                    Out::new(&reports, lines.join("\n"))
                }
                AgentsCmd::Remove { id, location } => {
                    let mut removed = Vec::new();
                    for env in agents::environments(location.as_deref())? {
                        let here = agents::list(&env).into_iter().find(|a| a.id == id);
                        if env.wsl.is_none()
                            || location.is_some()
                            || here.is_some_and(|a| a.mcp || a.skill == Some(true))
                        {
                            agents::remove(&env, &id)?;
                            removed.push(env.label);
                        }
                    }
                    Out::new(
                        json!({ "removed_from": removed }),
                        format!("removed Loom from {id} ({})", removed.join(", ")),
                    )
                }
                AgentsCmd::Skill { dir } => {
                    let p = agents::export_skill(&dir, loom_core::wsl::inside())?;
                    Out::new(json!({ "path": p }), format!("wrote {}", p.display()))
                }
            }
        }

        Command::Config(cmd) => match cmd {
            ConfigCmd::Get { key } => {
                let mut v = serde_json::to_value(&loom.config).expect("json");
                for secret in ["nexus_api_key", "nexus_cookies"] {
                    if let Some(k) = v.get_mut(secret) {
                        *k = json!("(set)");
                    }
                }
                let v = match key {
                    Some(k) => v.get(&k).cloned().unwrap_or(Value::Null),
                    None => v,
                };
                let text = serde_json::to_string_pretty(&v).expect("json");
                Out::new(v, text)
            }
            ConfigCmd::Set { key, value } => {
                let c = &mut loom.config;
                let cleared = |v: String| (!v.trim().is_empty()).then_some(v);
                match key.as_str() {
                    "nexus_api_key" => c.nexus_api_key = cleared(value),
                    "nexus_cookies" => c.nexus_cookies = cleared(value),
                    "nexus_user_agent" => c.nexus_user_agent = cleared(value),
                    "openvfs_dir" => c.openvfs_dir = Some(value.into()),
                    "marketplace" => c.marketplace = Some(value),
                    "launch_mode" => {
                        value.parse::<Mode>().or_else(|e| if value == "auto" { Ok(Mode::Mount) } else { Err(e) })?;
                        c.launch_mode = (value != "auto").then_some(value);
                    }
                    "tool_paths" => c.tool_paths = std::env::split_paths(&value).collect(),
                    "catalog_dirs" => c.catalog_dirs = std::env::split_paths(&value).collect(),
                    "show_adult_images" => c.show_adult_images = truthy(&value),
                    _ => return Err(Error::invalid(format!("unknown setting {key:?}"))),
                }
                loom.save_config()?;
                Out::ok(format!("set {key}"))
            }
        },
    })
}

fn truthy(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes")
}

/// A scene catalog, for people: what is applied, then one line per entry.
fn scenes_text(s: &loom_core::scenes::SceneList) -> String {
    let mut lines = vec![format!(
        "{} ({}, engine {}{})",
        s.title.as_deref().unwrap_or(&s.game),
        s.catalog.display(),
        s.engine,
        if s.can_apply { "" } else { "; Loom can list it but not apply it yet" }
    )];
    if let Some(a) = &s.applied {
        lines.push(format!(
            "applied: {} in {} ({})",
            a.id,
            a.output_mod,
            if a.enabled { "enabled" } else { "disabled in this profile" }
        ));
    }
    let entry = |e: &loom_core::scenes::Entry| {
        let mut line = format!("  {:<12} {}", e.id, e.title);
        if let Some(l) = &e.label {
            let _ = write!(line, "  → {l}");
        }
        if !e.tags.is_empty() {
            let _ = write!(line, "  [{}]", e.tags.join(", "));
        }
        if e.confidence == Some(loom_core::scenes::Confidence::Inferred) {
            line.push_str("  (inferred)");
        }
        line
    };
    for (name, list) in [("shortcuts", &s.shortcuts), ("scenes", &s.scenes)] {
        if !list.is_empty() {
            lines.push(format!("{name}:"));
            lines.extend(list.iter().map(entry));
        }
    }
    if s.filtered_out > 0 {
        lines.push(format!("({} more without that tag)", s.filtered_out));
    }
    lines.join("\n")
}

/// What an install did, for people: where files went and what a FOMOD asked.
fn install_text(r: &loom_core::mods::Installed) -> String {
    let mut lines = vec![format!("installed {} ({} files)", r.name, r.files)];
    lines.extend(r.layout.iter().map(|l| format!("  {l}")));
    if let Some(f) = &r.fomod {
        lines.push(format!("FOMOD {:?}:", f.name));
        lines.extend(f.chosen.iter().map(|c| format!("  + {c}")));
        lines.extend(f.guessed.iter().map(|g| format!("  ? guessed, nothing told them apart — {g}")));
        lines.extend(f.unused_choices.iter().map(|c| format!("  ! choice {c:?} matched nothing shown")));
        lines.extend(f.missing.iter().map(|m| format!("  ! the archive has no {m}")));
    }
    lines.extend(r.warnings.iter().map(|w| format!("  ! {w}")));
    if !r.contents.plugins.is_empty() {
        lines.push(format!("plugins: {}", r.contents.plugins.join(", ")));
    }
    if !r.contents.dlls.is_empty() {
        lines.push(format!("dlls: {}", r.contents.dlls.join(", ")));
    }
    lines.join("\n")
}
