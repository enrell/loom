//! # loom-mcp — Loom for AI agents
//!
//! A Model Context Protocol server over stdio (JSON-RPC 2.0, one message per
//! line). Every tool is a thin call into `loom-core` — the same functions the
//! CLI and the desktop app use — and returns JSON.
//!
//! Repair loop an agent should follow: `loom_doctor` → apply each problem's
//! `fix` (or the equivalent tool) → `loom_doctor` again until it is clean.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use loom_core::launch::{LaunchOptions, Mode};
use loom_core::mods::InstallOptions;
use loom_core::nexus::{DownloadOptions, InstallRequest};
use loom_core::{Error, Loom};
use serde_json::{Value, json};

const PROTOCOL: &str = "2025-06-18";

const INSTRUCTIONS: &str = "Loom manages game mods without touching the game folder. \
Game support comes from plugins: if a game is missing, search the marketplace (loom_market_search) and install its plugin. \
Mods are ordered: index 0 has the highest priority and wins file conflicts. \
For games with a plugin load order, masters must load before the plugins that need them. \
To fix a setup, call loom_doctor, apply the suggested fixes, and call loom_doctor again until it reports no errors. \
Tools (translators, editors) run inside the game's virtual view and write into a 'Generated - <tool>' mod. \
To download from Nexus Mods: loom_nexus_status, then loom_nexus_search (game id), loom_nexus_files for file ids, then loom_nexus_download (installs by default). \
Several mods at once: loom_nexus_install_many with each mod's id and the name you expect, one call for the whole list. \
That call downloads a few archives at a time and installs them in list order. \
loom_game_info reports the game's exact version and store: script extender mods ship one build per game version, and Loom already picks the build that fits (loom_nexus_files rates each file) and answers FOMOD installers by the game's version. \
Installs report what was installed and which FOMOD answers were guessed; to change an answer use loom_fomod_options and loom_mod_reinstall with choices, never unpack archives or copy files by hand. \
Check a setup with loom_doctor (it reads plugin DLLs and reports ones that will not load on this game version) before starting the game; loom_launch with timeout tests a start and returns the game's log findings.";

type Handler = fn(&mut Loom, &Value) -> loom_core::Result<Value>;

struct Tool {
    name: &'static str,
    description: &'static str,
    /// `(name, type, description, required)`.
    params: &'static [(&'static str, &'static str, &'static str, bool)],
    handler: Handler,
}

const GAME: (&str, &str, &str, bool) = ("game", "string", "Game id, e.g. skyrimse", true);

fn str_arg<'a>(args: &'a Value, key: &str) -> loom_core::Result<&'a str> {
    args.get(key).and_then(Value::as_str).ok_or_else(|| Error::invalid(format!("missing argument {key:?}")))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn usize_arg(args: &Value, key: &str) -> loom_core::Result<usize> {
    args.get(key)
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| Error::invalid(format!("missing integer argument {key:?}")))
}

fn u64_arg(args: &Value, key: &str) -> loom_core::Result<u64> {
    args.get(key).and_then(Value::as_u64).ok_or_else(|| Error::invalid(format!("missing integer argument {key:?}")))
}

fn bool_arg(args: &Value, key: &str) -> loom_core::Result<bool> {
    args.get(key).and_then(Value::as_bool).ok_or_else(|| Error::invalid(format!("missing boolean argument {key:?}")))
}

fn strings(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default()
}

#[allow(clippy::unnecessary_wraps)] // handlers all return Result
fn to_json(v: impl serde::Serialize) -> loom_core::Result<Value> {
    Ok(serde_json::to_value(v).expect("serializable"))
}

fn download_options(args: &Value) -> DownloadOptions {
    DownloadOptions {
        install: args.get("install").and_then(Value::as_bool).unwrap_or(true),
        choices: strings(args, "choices"),
        no_fomod: args.get("no_fomod").and_then(Value::as_bool).unwrap_or(false),
        expect: opt_str(args, "expect").map(String::from).filter(|s| !s.trim().is_empty()),
    }
}

fn install_requests(args: &Value) -> loom_core::Result<Vec<InstallRequest>> {
    let items = args
        .get("mods")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::invalid("missing argument \"mods\": a list of {mod_id, expect}"))?;
    items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            Ok(InstallRequest {
                mod_id: item
                    .get("mod_id")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| Error::invalid(format!("mods[{i}] needs an integer mod_id")))?,
                file_id: item.get("file_id").and_then(Value::as_u64),
                expect: item.get("expect").and_then(Value::as_str).map(String::from),
                choices: strings(item, "choices"),
            })
        })
        .collect()
}

fn mode(args: &Value) -> loom_core::Result<Option<Mode>> {
    opt_str(args, "mode").map(str::parse).transpose()
}

#[allow(clippy::too_many_lines)]
fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "loom_games",
            description: "Games supported by installed plugins: whether each is set up and where it was found.",
            params: &[],
            handler: |l, _| to_json(l.available_games()?),
        },
        Tool {
            name: "loom_game_add",
            description: "Set up a game from its installed plugin (detected automatically, or at path).",
            params: &[GAME, ("path", "string", "Game install folder, if detection fails", false)],
            handler: |l, a| {
                to_json(&l.add_game(str_arg(a, "game")?, opt_str(a, "path").map(std::path::Path::new))?.instance)
            },
        },
        Tool {
            name: "loom_game_info",
            description: "A set-up game: folder, active profile, executables, plugin, launch mode.",
            params: &[GAME],
            handler: |l, a| {
                let g = l.game(str_arg(a, "game")?)?;
                Ok(json!({ "id": g.id(), "name": g.spec().name, "path": g.root(), "profile": g.active_profile(),
                    "runtime": g.runtime(),
                    "plugin": g.plugin.lock, "executables": g.spec().executables, "has_load_order": g.has_load_order(),
                    "launch_mode": g.launch_mode(None) }))
            },
        },
        Tool {
            name: "loom_plugins",
            description: "Installed plugins with version, source and content hash.",
            params: &[],
            handler: |l, _| to_json(l.plugins.list()?.iter().map(|p| &p.lock).collect::<Vec<_>>()),
        },
        Tool {
            name: "loom_plugin_add",
            description: "Install a plugin from a local folder or an import path like github.com/owner/repo/dir@v1.0.0. Prefer loom_market_install for reviewed plugins.",
            params: &[("source", "string", "Folder or import path[@version]", true)],
            handler: |l, a| {
                let s = str_arg(a, "source")?;
                let p = if std::path::Path::new(s).is_dir() {
                    l.plugins.install_dir(std::path::Path::new(s))?
                } else {
                    l.plugins.install_remote(s, None)?
                };
                to_json(p.lock)
            },
        },
        Tool {
            name: "loom_plugin_remove",
            description: "Uninstall a plugin. The game's mods and profiles are kept and come back if the plugin is re-added.",
            params: &[("id", "string", "Plugin import path", true)],
            handler: |l, a| to_json(json!({ "removed": l.plugins.remove(str_arg(a, "id")?)? })),
        },
        Tool {
            name: "loom_market_search",
            description: "Search the marketplace of reviewed plugins by name, game id or tag (empty query lists all).",
            params: &[("query", "string", "Search text", false)],
            handler: |l, a| to_json(l.search_marketplace(opt_str(a, "query").unwrap_or(""))?),
        },
        Tool {
            name: "loom_market_install",
            description: "Install a marketplace plugin by import path or game id at a reviewed version (hash-verified).",
            params: &[
                ("plugin", "string", "Import path or game id", true),
                ("version", "string", "Reviewed version (default: latest)", false),
            ],
            handler: |l, a| to_json(l.install_from_marketplace(str_arg(a, "plugin")?, opt_str(a, "version"))?.lock),
        },
        Tool {
            name: "loom_mods",
            description: "Mods of the active profile in priority order (index 0 wins conflicts), with enabled state, size and source.",
            params: &[GAME],
            handler: |l, a| to_json(l.game(str_arg(a, "game")?)?.mods()?),
        },
        Tool {
            name: "loom_mod_install",
            description: "Install a mod from an archive (.zip/.7z/.rar) or folder. Placed at the top of the active profile, enabled. An archive with a FOMOD installer is installed through it, answered by the game's version; the result lists what was chosen and which answers were guesses.",
            params: &[
                GAME,
                ("source", "string", "Archive or folder path", true),
                ("name", "string", "Mod name (default: archive name)", false),
                ("replace", "boolean", "Replace an existing mod of that name", false),
                (
                    "choices",
                    "array",
                    "FOMOD answers: option names, or \"Group > Option\" (see loom_fomod_options)",
                    false,
                ),
                ("no_fomod", "boolean", "Ignore a FOMOD installer and lay the archive out by its folders", false),
            ],
            handler: |l, a| {
                let opts = InstallOptions {
                    name: opt_str(a, "name").map(String::from),
                    replace: a.get("replace").and_then(Value::as_bool).unwrap_or(false),
                    choices: strings(a, "choices"),
                    no_fomod: a.get("no_fomod").and_then(Value::as_bool).unwrap_or(false),
                    ..InstallOptions::default()
                };
                to_json(l.game(str_arg(a, "game")?)?.install_mod(std::path::Path::new(str_arg(a, "source")?), &opts)?)
            },
        },
        Tool {
            name: "loom_fomod_options",
            description: "The questions of an archive's FOMOD installer (steps, groups, options with the installer's own descriptions and how each fits this game) and the answers that would be used: the installer's recommendations for this game version, else the option whose text matches the version, else the first (marked ambiguous). Pass choices to preview other answers. Give either source (archive or folder) or mod (an installed mod, from its archive).",
            params: &[
                GAME,
                ("source", "string", "Archive or folder path", false),
                ("mod", "string", "Installed mod name (uses the archive it came from)", false),
                ("choices", "array", "Answers to apply: option names, or \"Group > Option\"", false),
            ],
            handler: |l, a| {
                let g = l.game(str_arg(a, "game")?)?;
                let choices = strings(a, "choices");
                let outcome = match (opt_str(a, "source"), opt_str(a, "mod")) {
                    (Some(s), _) => g.fomod_options(std::path::Path::new(s), &choices)?,
                    (None, Some(m)) => l.fomod_options_for_mod(str_arg(a, "game")?, m, &choices, &mut |_, _| {})?,
                    (None, None) => return Err(Error::invalid("pass source (an archive) or mod (an installed mod)")),
                };
                Ok(match outcome {
                    Some(o) => {
                        json!({ "installer": true, "name": o.name, "steps": o.steps, "unused_choices": o.unused_choices })
                    }
                    None => json!({ "installer": false }),
                })
            },
        },
        Tool {
            name: "loom_mod_reinstall",
            description: "Install a mod again from the archive it came from (downloaded again from Nexus when the archive is gone), keeping its place in the profile. This is how a FOMOD is answered differently: pass choices.",
            params: &[
                GAME,
                ("name", "string", "Installed mod name", true),
                ("choices", "array", "FOMOD answers: option names, or \"Group > Option\"", false),
                ("no_fomod", "boolean", "Ignore a FOMOD installer and lay the archive out by its folders", false),
            ],
            handler: |l, a| {
                to_json(l.reinstall_mod(
                    str_arg(a, "game")?,
                    str_arg(a, "name")?,
                    &strings(a, "choices"),
                    a.get("no_fomod").and_then(Value::as_bool).unwrap_or(false),
                    &mut |_, _| {},
                )?)
            },
        },
        Tool {
            name: "loom_mod_files",
            description: "The files of an installed mod (paths relative to the game folder), optionally only those matching filter (a *.dll style pattern, or part of a path). Use this instead of a shell to check what a mod contains.",
            params: &[
                GAME,
                ("name", "string", "Mod name", true),
                ("filter", "string", "Pattern like *.dll, or part of a path", false),
                ("limit", "integer", "At most this many files (default 100)", false),
            ],
            handler: |l, a| {
                let limit = a.get("limit").and_then(Value::as_u64).map_or(100, |n| n as usize);
                to_json(l.game(str_arg(a, "game")?)?.mod_files(str_arg(a, "name")?, opt_str(a, "filter"), limit)?)
            },
        },
        Tool {
            name: "loom_mod_set_enabled",
            description: "Enable or disable a mod in the active profile.",
            params: &[GAME, ("name", "string", "Mod name", true), ("enabled", "boolean", "true to enable", true)],
            handler: |l, a| {
                l.game(str_arg(a, "game")?)?.set_mod_enabled(str_arg(a, "name")?, bool_arg(a, "enabled")?)?;
                Ok(json!({ "ok": true }))
            },
        },
        Tool {
            name: "loom_mod_move",
            description: "Move a mod to a priority index (0 = highest priority, wins conflicts).",
            params: &[GAME, ("name", "string", "Mod name", true), ("index", "integer", "New index", true)],
            handler: |l, a| {
                l.game(str_arg(a, "game")?)?.move_mod(str_arg(a, "name")?, usize_arg(a, "index")?)?;
                Ok(json!({ "ok": true }))
            },
        },
        Tool {
            name: "loom_mod_remove",
            description: "Delete a mod (its folder and every profile entry). Irreversible.",
            params: &[GAME, ("name", "string", "Mod name", true)],
            handler: |l, a| {
                l.game(str_arg(a, "game")?)?.remove_mod(str_arg(a, "name")?)?;
                Ok(json!({ "ok": true }))
            },
        },
        Tool {
            name: "loom_conflicts",
            description: "Files provided by more than one enabled mod: winner and losers.",
            params: &[GAME],
            handler: |l, a| to_json(l.game(str_arg(a, "game")?)?.conflicts()?),
        },
        Tool {
            name: "loom_load_order",
            description: "Plugin-file load order with active state, masters, master/light flags and provider.",
            params: &[GAME],
            handler: |l, a| to_json(l.game(str_arg(a, "game")?)?.load_order()?),
        },
        Tool {
            name: "loom_load_order_set_active",
            description: "Activate or deactivate a plugin file (e.g. MyMod.esp).",
            params: &[
                GAME,
                ("plugin", "string", "Plugin file name", true),
                ("active", "boolean", "true to activate", true),
            ],
            handler: |l, a| {
                l.game(str_arg(a, "game")?)?.set_plugin_active(str_arg(a, "plugin")?, bool_arg(a, "active")?)?;
                Ok(json!({ "ok": true }))
            },
        },
        Tool {
            name: "loom_load_order_move",
            description: "Move a plugin file to a position (0 = loads first; game masters stay on top).",
            params: &[GAME, ("plugin", "string", "Plugin file name", true), ("index", "integer", "New position", true)],
            handler: |l, a| {
                l.game(str_arg(a, "game")?)?.move_plugin(str_arg(a, "plugin")?, usize_arg(a, "index")?)?;
                Ok(json!({ "ok": true }))
            },
        },
        Tool {
            name: "loom_load_order_sort",
            description: "Sort the load order: masters first and every plugin after its masters, otherwise keeping the current order.",
            params: &[GAME],
            handler: |l, a| to_json(l.game(str_arg(a, "game")?)?.sort_load_order()?),
        },
        Tool {
            name: "loom_doctor",
            description: "Every problem with the game setup, each with a code and a suggested fix. Run after changes until no errors remain.",
            params: &[GAME],
            handler: |l, a| to_json(l.game(str_arg(a, "game")?)?.doctor()),
        },
        Tool {
            name: "loom_profiles",
            description: "Profiles of a game and which one is active.",
            params: &[GAME],
            handler: |l, a| {
                let g = l.game(str_arg(a, "game")?)?;
                Ok(json!({ "active": g.active_profile(), "profiles": g.profiles()? }))
            },
        },
        Tool {
            name: "loom_profile_create",
            description: "Create a profile, empty (all mods disabled) or copied from another.",
            params: &[GAME, ("name", "string", "New profile name", true), ("from", "string", "Profile to copy", false)],
            handler: |l, a| {
                l.game(str_arg(a, "game")?)?.create_profile(str_arg(a, "name")?, opt_str(a, "from"))?;
                Ok(json!({ "ok": true }))
            },
        },
        Tool {
            name: "loom_profile_switch",
            description: "Make a profile the active one.",
            params: &[GAME, ("name", "string", "Profile name", true)],
            handler: |l, a| {
                l.game(str_arg(a, "game")?)?.switch_profile(str_arg(a, "name")?)?;
                Ok(json!({ "ok": true }))
            },
        },
        Tool {
            name: "loom_tools",
            description: "Companion tools for the game (translators, editors) and whether each is installed.",
            params: &[GAME],
            handler: |l, a| to_json(l.game(str_arg(a, "game")?)?.tools()?),
        },
        Tool {
            name: "loom_tool_run",
            description: "Run a tool inside the game's virtual view and wait for it; its output becomes the 'Generated - <tool>' mod. Interactive tools need the user at the screen.",
            params: &[
                GAME,
                ("tool", "string", "Tool id", true),
                ("args", "array", "Extra arguments; {game} expands to the game folder as the tool sees it", false),
                ("mode", "string", "mount or hook", false),
            ],
            handler: |l, a| {
                to_json(l.game(str_arg(a, "game")?)?.run_tool(str_arg(a, "tool")?, &strings(a, "args"), mode(a)?)?)
            },
        },
        Tool {
            name: "loom_scenes",
            description: "The game's scene catalog (a <game id>.json in one of the catalog_dirs): named shortcuts and indexed scenes, each with the label the game starts at, tags and the values set first; plus the entry applied now and whether its mod is enabled. can_apply is false when Loom has no adapter for the catalog's engine yet.",
            params: &[GAME, ("tag", "string", "Only entries with this tag", false)],
            handler: |l, a| to_json(l.game(str_arg(a, "game")?)?.scenes(opt_str(a, "tag"))?),
        },
        Tool {
            name: "loom_scene_apply",
            description: "Make a new game start at a shortcut or scene from loom_scenes. Writes the engine's small start file into the 'Generated - Scenes' mod (enabled in the active profile, replacing any earlier shortcut); the game folder is never written. Only when the user asked for that scene. Undo with loom_scene_clear or by disabling the mod.",
            params: &[GAME, ("id", "string", "Shortcut or scene id from loom_scenes", true)],
            handler: |l, a| to_json(l.game(str_arg(a, "game")?)?.apply_scene(str_arg(a, "id")?)?),
        },
        Tool {
            name: "loom_scene_clear",
            description: "Remove the scene shortcut (the 'Generated - Scenes' mod and what the engine compiled from it): the game starts as usual again.",
            params: &[GAME],
            handler: |l, a| to_json(l.game(str_arg(a, "game")?)?.clear_scene()?),
        },
        Tool {
            name: "loom_overwrite_to_mod",
            description: "Move files the game wrote (the overwrite folder) into a mod.",
            params: &[GAME, ("name", "string", "Mod to create or extend", true)],
            handler: |l, a| {
                to_json(json!({ "moved": l.game(str_arg(a, "game")?)?.overwrite_to_mod(str_arg(a, "name")?)? }))
            },
        },
        Tool {
            name: "loom_launch",
            description: "Start the game with the active profile and wait until it exits (and until everything it started from the virtual view exits, so launchers like a script extender's loader work). Only when the user asked to play, or to test a setup: with timeout the game is stopped after that many seconds. The result includes the logs written during the run with the lines that look like problems (disabled or incompatible plugins, errors); a game that loads many mods can take minutes to reach its menu, so use a timeout of several minutes.",
            params: &[
                GAME,
                ("exe", "string", "Executable id (default: the game's default)", false),
                ("args", "array", "Arguments", false),
                ("mode", "string", "mount or hook", false),
                ("timeout", "integer", "Stop the game after this many seconds and report", false),
            ],
            handler: |l, a| {
                let opts = LaunchOptions {
                    exe: opt_str(a, "exe").map(String::from),
                    args: strings(a, "args"),
                    mode: mode(a)?,
                    timeout: a.get("timeout").and_then(Value::as_u64).map(std::time::Duration::from_secs),
                };
                to_json(l.game(str_arg(a, "game")?)?.launch(&opts)?)
            },
        },
        Tool {
            name: "loom_nexus_status",
            description: "Whether Nexus Mods downloads are ready (API key or captured browser session on this machine) and as whom.",
            params: &[],
            handler: |l, _| to_json(l.nexus_status()?),
        },
        Tool {
            name: "loom_nexus_login",
            description: "Sign in to Nexus Mods in a guest browser window and save the session, so downloads work. When an account is already saved, refreshes Cloudflare's clearance in that window without asking for the password; the sign-in form opens only if that account is signed out. Pass force to open the sign-in form anyway (switch account). Saved passwords are not filled in, and the user's own browser is not touched. Returns the cookie names it captured and whether Cloudflare accepted the session. The window is closed and its profile deleted afterwards.",
            params: &[
                ("timeout", "integer", "Seconds to wait for the user to sign in (default 360)", false),
                ("browser", "string", "Browser executable to use instead of looking for Edge or Chrome", false),
                ("keep_open", "boolean", "Leave the browser open afterwards, to sign in again in that window", false),
                ("force", "boolean", "Open the sign-in form even when an account is already saved", false),
            ],
            handler: |l, a| {
                let opts = loom_core::nexus::login::Options {
                    timeout: std::time::Duration::from_secs(a.get("timeout").and_then(Value::as_u64).unwrap_or(360)),
                    browser: opt_str(a, "browser").map(PathBuf::from),
                    keep_open: a.get("keep_open").and_then(Value::as_bool).unwrap_or(false),
                    force: a.get("force").and_then(Value::as_bool).unwrap_or(false),
                };
                to_json(l.nexus_login(&opts)?)
            },
        },
        Tool {
            name: "loom_nexus_search",
            description: "Search Nexus Mods for a game's mods by name, best-endorsed first (empty query lists the game's top mods). The filters narrow the search the way the Nexus Mods website does: category, language, adult content, download and endorsement counts, and when the mod was updated.",
            params: &[
                GAME,
                ("query", "string", "Search text (empty lists the game's most endorsed mods)", false),
                ("count", "integer", "Results to return (default 10, max 50)", false),
                ("category", "string", "Only mods in this category (Armour, Patches, …)", false),
                ("language", "string", "Only mods in this language (English, …)", false),
                ("min_downloads", "integer", "Only mods with at least this many downloads", false),
                ("min_endorsements", "integer", "Only mods with at least this many endorsements", false),
                ("updated_days", "integer", "Only mods updated in the last N days", false),
                ("has_updates", "boolean", "Only mods with an update file", false),
                ("adult", "boolean", "false leaves adult content out, true keeps only it", false),
                ("sort", "string", "endorsements, relevance, downloads, updated, created or name", false),
            ],
            handler: |l, a| {
                let count = a.get("count").and_then(Value::as_u64).map_or(10, |c| c as usize);
                let updated_days = a.get("updated_days").and_then(Value::as_u64);
                let updated_after = updated_days.map(|d| {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs() as i64;
                    (now - d as i64 * 86400).max(0)
                });
                let filter = loom_core::nexus::SearchFilter {
                    query: Some(opt_str(a, "query").unwrap_or("").to_owned()),
                    category: opt_str(a, "category").map(str::to_owned),
                    adult: a.get("adult").and_then(Value::as_bool),
                    min_downloads: a.get("min_downloads").and_then(Value::as_u64),
                    min_endorsements: a.get("min_endorsements").and_then(Value::as_u64),
                    updated_after,
                    created_after: None,
                    language: opt_str(a, "language").map(str::to_owned),
                    has_updates: a.get("has_updates").and_then(Value::as_bool),
                    sort: match opt_str(a, "sort").unwrap_or("endorsements") {
                        "relevance" => loom_core::nexus::SearchSort::Relevance,
                        "downloads" => loom_core::nexus::SearchSort::Downloads,
                        "unique_downloads" => loom_core::nexus::SearchSort::UniqueDownloads,
                        "updated" => loom_core::nexus::SearchSort::Updated,
                        "created" => loom_core::nexus::SearchSort::Created,
                        "name" => loom_core::nexus::SearchSort::Name,
                        _ => loom_core::nexus::SearchSort::Endorsements,
                    },
                    offset: None,
                };
                to_json(l.nexus_search_filtered(str_arg(a, "game")?, &filter, count)?)
            },
        },
        Tool {
            name: "loom_nexus_files",
            description: "A Nexus mod's files, old builds included, with plain-text descriptions, each rated against this game's exact version and store (fit: match or mismatch, and why), and the file loom_nexus_download takes without a file_id. Old files are where authors keep the builds for earlier game versions (a file saying 'for game versions v1.5.x / v1.6.x' fits 1.6.1179); they are listed by default and recommended when every current file is built for another version. Pass all=false for current files only.",
            params: &[
                GAME,
                ("mod_id", "integer", "Nexus mod id", true),
                (
                    "all",
                    "boolean",
                    "Include archived, removed and old files (default true; false shows current files only)",
                    false,
                ),
            ],
            handler: |l, a| {
                let all = a.get("all").and_then(Value::as_bool).unwrap_or(true);
                to_json(l.nexus_file_list(str_arg(a, "game")?, u64_arg(a, "mod_id")?, all)?)
            },
        },
        Tool {
            name: "loom_nexus_mod",
            description: "Structured details of a Nexus mod: README/description (installation instructions), requirements (other mods and DLCs), tags and files. The files include old builds, each with its fit for this game and the one a download takes (recommended). Pass either url or (game + mod_id).",
            params: &[
                ("game", "string", "Game id, e.g. skyrimse (optional when url is given)", false),
                ("mod_id", "integer", "Nexus mod id (optional when url is given)", false),
                ("url", "string", "Nexus mod page URL (https://www.nexusmods.com/<domain>/mods/<id>)", false),
            ],
            handler: |l, a| {
                if let Some(url) = opt_str(a, "url").filter(|u| !u.trim().is_empty()) {
                    to_json(l.nexus_mod_by_url(url)?)
                } else {
                    to_json(l.nexus_mod(str_arg(a, "game")?, u64_arg(a, "mod_id")?)?)
                }
            },
        },
        Tool {
            name: "loom_nexus_download",
            description: "Download a mod from Nexus Mods into the game and install it (downloads only with install=false). Pass either url (https://www.nexusmods.com/<domain>/mods/<id> or nxm://...) or (game + mod_id). Without file_id it takes the current main file that fits this game's version and store, else the newest old file that fits (authors keep the builds for earlier game versions there), else the newest main file. Pass expect (the mod's name) to be refused, before anything is downloaded, when the id turns out to be another mod. Archives are named <mod>-<id>-<file> and reused when already downloaded. FOMOD installers are answered by the game's version; pass choices to answer differently. The result's dependencies lists Nexus requirements that are not already enabled: missing mods (Nexus name and mod id — a plugin file is often not named after the mod), mods installed but disabled, requirements hosted outside Nexus, and required DLC. This download does not install them.",
            params: &[
                ("game", "string", "Game id, e.g. skyrimse (optional when url is given)", false),
                ("mod_id", "integer", "Nexus mod id (optional when url is given)", false),
                ("url", "string", "Nexus mod page URL or nxm:// link", false),
                ("file_id", "integer", "File to download (default: the one that fits the game)", false),
                ("install", "boolean", "Install after downloading (default true)", false),
                (
                    "expect",
                    "string",
                    "The mod's name; refuse the download when the page title does not contain it",
                    false,
                ),
                ("choices", "array", "FOMOD answers: option names, or \"Group > Option\"", false),
                ("no_fomod", "boolean", "Ignore a FOMOD installer and lay the archive out by its folders", false),
            ],
            handler: |l, a| {
                let file_id = a.get("file_id").and_then(Value::as_u64);
                let opts = download_options(a);
                if let Some(url) = opt_str(a, "url").filter(|u| !u.trim().is_empty()) {
                    to_json(l.nexus_download_url_with(url, file_id, &opts, &mut |_, _| {})?)
                } else {
                    to_json(l.nexus_download_with(
                        str_arg(a, "game")?,
                        u64_arg(a, "mod_id")?,
                        file_id,
                        &opts,
                        &mut |_, _| {},
                    )?)
                }
            },
        },
        Tool {
            name: "loom_nexus_install_many",
            description: "Download and install several Nexus mods in one call. Up to 4 archives download at once; installs then run in list order, so the last item ends up at the top of the mod list. Each item is {mod_id, expect (the mod's name, checked before downloading), file_id?, choices?}. A failing item does not stop the others, except a failure that would hit them all (no credentials, a Cloudflare block, a full disk): then mods not started are reported skipped, and archives already downloaded are still installed. Each installed item's dependencies lists Nexus requirements that are not already enabled, by Nexus name and mod id (a plugin file is often not named after the mod). This call does not install those requirements. Prefer this to many loom_nexus_download calls; follow with one loom_load_order_sort and loom_doctor.",
            params: &[GAME, ("mods", "install_requests", "Mods to install, in order", true)],
            handler: |l, a| {
                let requests = install_requests(a)?;
                to_json(l.nexus_install_many(str_arg(a, "game")?, &requests, &mut |_, _, _| {})?)
            },
        },
        Tool {
            name: "loom_nxm_download",
            description: "Download a Nexus Mods nxm:// link (from the site's Mod Manager Download button) and install it. Works with an API key or with a captured browser session.",
            params: &[
                ("url", "string", "nxm:// link", true),
                ("install", "boolean", "Install after downloading (default true)", false),
                (
                    "expect",
                    "string",
                    "The mod's name; refuse the download when the page title does not contain it",
                    false,
                ),
                ("choices", "array", "FOMOD answers: option names, or \"Group > Option\"", false),
            ],
            handler: |l, a| to_json(l.handle_nxm_with(str_arg(a, "url")?, &download_options(a), &mut |_, _| {})?),
        },
        Tool {
            name: "loom_downloads",
            description: "Archives in the game's downloads folder, largest first, with the mods installed from each.",
            params: &[GAME],
            handler: |l, a| to_json(l.game(str_arg(a, "game")?)?.downloads()?),
        },
        Tool {
            name: "loom_downloads_clean",
            description: "Delete every archive in the downloads folder to free disk space. Installed mods are untouched; a mod that needs its archive again (loom_mod_reinstall) downloads it again.",
            params: &[GAME],
            handler: |l, a| to_json(l.game(str_arg(a, "game")?)?.clean_downloads()?),
        },
        Tool {
            name: "loom_disk_usage",
            description: "Where the game's library space goes, in bytes: installed mods, downloaded archives (freeable with loom_downloads_clean), the overwrite folder, and free space on the drive. Use it to answer 'what is filling my disk' with real numbers.",
            params: &[GAME],
            handler: |l, a| to_json(l.game(str_arg(a, "game")?)?.disk_usage()?),
        },
    ]
}

fn schema(t: &Tool) -> Value {
    let mut props = serde_json::Map::new();
    let mut required = Vec::new();
    for (name, ty, desc, req) in t.params {
        let mut p = json!({ "type": ty, "description": desc });
        if *ty == "array" {
            p["items"] = json!({ "type": "string" });
        } else if *ty == "install_requests" {
            p["type"] = json!("array");
            p["items"] = json!({
                "type": "object",
                "properties": {
                    "mod_id": { "type": "integer", "description": "Nexus mod id" },
                    "expect": { "type": "string", "description": "The mod's name; the install is refused if the page title does not contain it" },
                    "file_id": { "type": "integer", "description": "File to download (default: the one that fits the game)" },
                    "choices": { "type": "array", "items": { "type": "string" }, "description": "FOMOD answers" },
                },
                "required": ["mod_id"],
            });
        }
        props.insert((*name).into(), p);
        if *req {
            required.push(*name);
        }
    }
    json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
}

/// Handles one JSON-RPC message; `None` for notifications.
pub fn handle(home: &PathBuf, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned()?;
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL),
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "loom", "version": env!("CARGO_PKG_VERSION") },
            "instructions": INSTRUCTIONS,
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({
            "tools": tools().iter().map(|t| json!({ "name": t.name, "description": t.description, "inputSchema": schema(t) })).collect::<Vec<_>>()
        })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match tools().into_iter().find(|t| t.name == name) {
                None => Err((-32602, format!("unknown tool {name:?}"))),
                Some(t) => {
                    let out = Loom::open(home).and_then(|mut l| (t.handler)(&mut l, &args));
                    Ok(match out {
                        Ok(v) => json!({
                            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).expect("json") }],
                            "structuredContent": if v.is_object() { v.clone() } else { json!({ "result": v }) },
                            "isError": false,
                        }),
                        Err(e) => {
                            json!({ "content": [{ "type": "text", "text": e.to_string() }], "isError": true })
                        }
                    })
                }
            }
        }
        _ => Err((-32601, format!("method {method:?} not found"))),
    };
    Some(match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err((code, message)) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
        }
    })
}

/// Serves MCP on stdin/stdout until stdin closes. The library is reopened for
/// every call, so changes made in the app or CLI meanwhile are seen.
pub fn serve_stdio(loom: &Loom) -> std::io::Result<()> {
    let home = loom.home().to_path_buf();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&home, &msg),
            Err(e) => {
                Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": e.to_string() } }))
            }
        };
        if let Some(r) = reply {
            writeln!(stdout, "{r}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_basics() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().to_path_buf();
        let init = handle(&home, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } })).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "loom");
        assert!(handle(&home, &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
        let list = handle(&home, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert!(tools.len() > 20);
        assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));
        let call = handle(&home, &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "loom_games", "arguments": {} } })).unwrap();
        assert_eq!(call["result"]["isError"], false);
        let bad = handle(&home, &json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "loom_mods", "arguments": { "game": "nope" } } })).unwrap();
        assert_eq!(bad["result"]["isError"], true);
        let unknown = handle(&home, &json!({ "jsonrpc": "2.0", "id": 5, "method": "nope" })).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
    }

    #[test]
    fn the_new_tools_have_usable_schemas() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().to_path_buf();
        let list = handle(&home, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        let tool = |name: &str| tools.iter().find(|t| t["name"] == name).unwrap_or_else(|| panic!("no tool {name}"));
        for name in [
            "loom_fomod_options",
            "loom_mod_reinstall",
            "loom_mod_files",
            "loom_nexus_install_many",
            "loom_downloads",
            "loom_downloads_clean",
            "loom_disk_usage",
            "loom_scenes",
            "loom_scene_apply",
            "loom_scene_clear",
        ] {
            assert_eq!(tool(name)["inputSchema"]["type"], "object");
        }
        // A list of mods is an array of objects, with the mod id required in each.
        let mods = &tool("loom_nexus_install_many")["inputSchema"]["properties"]["mods"];
        assert_eq!(mods["type"], "array");
        assert_eq!(mods["items"]["type"], "object");
        assert_eq!(mods["items"]["required"], json!(["mod_id"]));
        assert_eq!(mods["items"]["properties"]["choices"]["items"]["type"], "string");
        assert_eq!(tool("loom_nexus_install_many")["inputSchema"]["required"], json!(["game", "mods"]));
        // Answers, name checks and timeouts are offered where they matter.
        for (name, param) in [
            ("loom_mod_install", "choices"),
            ("loom_nexus_download", "expect"),
            ("loom_nexus_download", "choices"),
            ("loom_nexus_files", "all"),
            ("loom_launch", "timeout"),
            ("loom_scenes", "tag"),
        ] {
            assert!(tool(name)["inputSchema"]["properties"].get(param).is_some(), "{name} lacks {param}");
        }
        // Bad calls are errors the agent can read, not crashes.
        let call = |name: &str, args: Value| {
            handle(&home, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap()
        };
        let bad = call("loom_nexus_install_many", json!({ "game": "nope", "mods": [{ "expect": "x" }] }));
        assert_eq!(bad["result"]["isError"], true);
        let none = call("loom_fomod_options", json!({ "game": "nope" }));
        assert_eq!(none["result"]["isError"], true);
        assert_eq!(tool("loom_scene_apply")["inputSchema"]["required"], json!(["game", "id"]));
        let no_id = call("loom_scene_apply", json!({ "game": "nope" }));
        assert_eq!(no_id["result"]["isError"], true);
    }
}
