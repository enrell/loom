//! Loom desktop: a Tauri shell over `loom-core`.
//!
//! Every command opens the library fresh (so changes made from the CLI or by
//! an agent over MCP show up immediately) and calls the same core function the
//! CLI does. Long operations (installs, downloads, launches) run on worker
//! threads and report through events.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use loom_core::launch::{LaunchOptions, Mode};
use loom_core::mods::InstallOptions;
use loom_core::{Game, Loom};
use serde_json::{Value, json};
use tauri::webview::{PageLoadEvent, WebviewBuilder};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, Url, Webview, WebviewUrl, Window};

type Res<T> = Result<T, String>;

const NEXUS_HOME: &str = "https://www.nexusmods.com/games";

/// True while the UI shows the embedded Nexus browser. The background probe
/// stays quiet then so it does not talk over the page the user is reading.
static NEXUS_SHOWN: AtomicBool = AtomicBool::new(false);
/// Logs the "session refused" line once per refusal, not every minute.
static NEXUS_WARNED: AtomicBool = AtomicBool::new(false);

struct App {
    home: PathBuf,
    pending_nxm: Mutex<Vec<String>>,
}

fn s(e: impl ToString) -> String {
    e.to_string()
}

fn loom(app: &App) -> Res<Loom> {
    Loom::open(&app.home).map_err(s)
}

fn game(app: &App, id: &str) -> Res<Game> {
    loom(app)?.game(id).map_err(s)
}

fn json(v: impl serde::Serialize) -> Res<Value> {
    serde_json::to_value(v).map_err(s)
}

/// Runs blocking core work off the async runtime's reactor threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(s)?
}

// ---------------------------------------------------------------- library

#[tauri::command]
async fn library(app: State<'_, App>) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || library_json(&Loom::open(&home).map_err(s)?)).await
}

fn library_json(l: &Loom) -> Res<Value> {
    let games: Vec<Value> = l
        .game_ids()
        .map_err(s)?
        .into_iter()
        .map(|id| match l.game(&id) {
            Ok(g) => json!({ "id": id, "name": g.spec().name, "ok": true, "profile": g.active_profile() }),
            Err(e) => json!({ "id": id, "name": id, "ok": false, "error": e.to_string() }),
        })
        .collect();
    Ok(json!({ "home": l.home(), "games": games, "plugins": l.plugins.list().map_err(s)?.len() }))
}

#[tauri::command]
async fn available_games(app: State<'_, App>) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || json(Loom::open(&home).map_err(s)?.available_games().map_err(s)?)).await
}

#[tauri::command]
async fn game_add(app: State<'_, App>, id: String, path: Option<String>) -> Res<Value> {
    let l = loom(&app)?;
    let g = l.add_game(&id, path.as_deref().map(std::path::Path::new)).map_err(s)?;
    json(&g.instance)
}

#[tauri::command]
async fn game_overview(app: State<'_, App>, id: String) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || {
        let g = Loom::open(&home).map_err(s)?.game(&id).map_err(s)?;
        let spec = g.spec();
        Ok(json!({
            "id": g.id(), "name": spec.name, "path": g.root(), "profile": g.active_profile(),
            "profiles": g.profiles().map_err(s)?, "executables": spec.executables,
            "nexus_domain": spec.nexus_domain, "has_load_order": g.has_load_order(),
            "launch_mode": g.launch_mode(None), "plugin": g.plugin.lock,
            "programs": g.programs(),
            // Tools found on this machine that start next to the game (LOOT).
            "launchers": g.tools().map_err(s)?.into_iter().filter(|t| t.launcher && t.found.is_some())
                .map(|t| json!({ "id": t.id, "name": t.name, "path": t.found })).collect::<Vec<_>>(),
        }))
    })
    .await
}

/// Points the game at another install folder.
#[tauri::command]
async fn game_set_path(app: State<'_, App>, id: String, path: String) -> Res<()> {
    loom(&app)?.set_game_path(&id, std::path::Path::new(&path)).map_err(s)
}

/// Adds a program to start inside the game's view.
#[tauri::command]
async fn program_add(app: State<'_, App>, game: String, name: String, path: String, args: Option<String>) -> Res<Value> {
    let mut g = self::game(&app, &game)?;
    let args = args.as_deref().map(split_args).unwrap_or_default();
    json(g.add_program(&name, std::path::Path::new(&path), args).map_err(s)?)
}

#[tauri::command]
async fn program_remove(app: State<'_, App>, game: String, id: String) -> Res<()> {
    let mut g = self::game(&app, &game)?;
    g.remove_program(&id).map_err(s)
}

/// Splits a command line: spaces separate arguments, double quotes keep
/// spaces inside one.
fn split_args(line: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

// ---------------------------------------------------------------- disk space

/// Where the game's library space goes. Walks the mods folder, so it runs off the UI thread.
#[tauri::command]
async fn disk_usage(app: State<'_, App>, game: String) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || json(Loom::open(&home).map_err(s)?.game(&game).map_err(s)?.disk_usage().map_err(s)?)).await
}

/// Deletes the downloaded archives; installed mods stay.
#[tauri::command]
async fn downloads_clean(app: State<'_, App>, game: String) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || json(Loom::open(&home).map_err(s)?.game(&game).map_err(s)?.clean_downloads().map_err(s)?)).await
}

// ---------------------------------------------------------------- mods

#[tauri::command]
async fn mods(app: State<'_, App>, game: String) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || json(Loom::open(&home).map_err(s)?.game(&game).map_err(s)?.mods().map_err(s)?)).await
}

#[tauri::command]
async fn mod_install(app: State<'_, App>, game: String, source: String) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || {
        let g = Loom::open(&home).map_err(s)?.game(&game).map_err(s)?;
        json(g.install_mod(std::path::Path::new(&source), &InstallOptions::default()).map_err(s)?)
    })
    .await
}

#[tauri::command]
async fn mod_set_enabled(app: State<'_, App>, game: String, name: String, enabled: bool) -> Res<()> {
    self::game(&app, &game)?.set_mod_enabled(&name, enabled).map_err(s)
}

#[tauri::command]
async fn mod_move(app: State<'_, App>, game: String, name: String, index: usize) -> Res<()> {
    self::game(&app, &game)?.move_mod(&name, index).map_err(s)
}

#[tauri::command]
async fn mod_remove(app: State<'_, App>, game: String, name: String) -> Res<()> {
    self::game(&app, &game)?.remove_mod(&name).map_err(s)
}

#[tauri::command]
async fn conflicts(app: State<'_, App>, game: String) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || json(Loom::open(&home).map_err(s)?.game(&game).map_err(s)?.conflicts().map_err(s)?)).await
}

// ---------------------------------------------------------------- load order, doctor, profiles

#[tauri::command]
async fn load_order(app: State<'_, App>, game: String) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || json(Loom::open(&home).map_err(s)?.game(&game).map_err(s)?.load_order().map_err(s)?)).await
}

#[tauri::command]
async fn plugin_set_active(app: State<'_, App>, game: String, name: String, active: bool) -> Res<()> {
    self::game(&app, &game)?.set_plugin_active(&name, active).map_err(s)
}

#[tauri::command]
async fn plugin_move(app: State<'_, App>, game: String, name: String, index: usize) -> Res<()> {
    self::game(&app, &game)?.move_plugin(&name, index).map_err(s)
}

#[tauri::command]
async fn load_order_sort(app: State<'_, App>, game: String) -> Res<Value> {
    json(self::game(&app, &game)?.sort_load_order().map_err(s)?)
}

#[tauri::command]
async fn doctor(app: State<'_, App>, game: String) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || json(Loom::open(&home).map_err(s)?.game(&game).map_err(s)?.doctor())).await
}

#[tauri::command]
async fn profile_switch(app: State<'_, App>, game: String, name: String) -> Res<()> {
    self::game(&app, &game)?.switch_profile(&name).map_err(s)
}

#[tauri::command]
async fn profile_create(app: State<'_, App>, game: String, name: String, from: Option<String>) -> Res<()> {
    self::game(&app, &game)?.create_profile(&name, from.as_deref()).map_err(s)
}

#[tauri::command]
async fn overwrite_to_mod(app: State<'_, App>, game: String, name: String) -> Res<usize> {
    self::game(&app, &game)?.overwrite_to_mod(&name).map_err(s)
}

// ---------------------------------------------------------------- launch & tools

/// Starts the game on a worker thread; `launch-finished` carries the report.
#[tauri::command]
async fn launch(
    app: State<'_, App>,
    handle: AppHandle,
    game: String,
    exe: Option<String>,
    mode: Option<String>,
) -> Res<()> {
    let g = self::game(&app, &game)?;
    let mode = mode.map(|m| m.parse::<Mode>()).transpose().map_err(s)?;
    std::thread::spawn(move || {
        let r = g.launch(&LaunchOptions { exe, mode, ..LaunchOptions::default() });
        let _ = handle.emit_to(
            "ui",
            "launch-finished",
            match r {
                Ok(rep) => json!({ "game": game, "report": rep }),
                Err(e) => json!({ "game": game, "error": e.to_string() }),
            },
        );
    });
    Ok(())
}

#[tauri::command]
async fn tools(app: State<'_, App>, game: String) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || json(Loom::open(&home).map_err(s)?.game(&game).map_err(s)?.tools().map_err(s)?)).await
}

#[tauri::command]
async fn tool_run(app: State<'_, App>, handle: AppHandle, game: String, tool: String) -> Res<()> {
    let g = self::game(&app, &game)?;
    std::thread::spawn(move || {
        let r = g.run_tool(&tool, &[], None);
        let _ = handle.emit_to(
            "ui",
            "tool-finished",
            match r {
                Ok(rep) => json!({ "game": game, "report": rep }),
                Err(e) => json!({ "game": game, "tool": tool, "error": e.to_string() }),
            },
        );
    });
    Ok(())
}

// ---------------------------------------------------------------- plugins & marketplace

#[tauri::command]
async fn plugins(app: State<'_, App>) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || {
        let list = Loom::open(&home).map_err(s)?.plugins.list().map_err(s)?;
        Ok(Value::Array(
            list.iter()
                .map(|p| json!({ "lock": p.lock, "name": p.manifest.plugin.name, "game": p.manifest.game.as_ref().map(|g| &g.id), "tools": p.manifest.tools.len() }))
                .collect(),
        ))
    })
    .await
}

#[tauri::command]
async fn market_search(app: State<'_, App>, query: String) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || json(Loom::open(&home).map_err(s)?.search_marketplace(&query).map_err(s)?)).await
}

#[tauri::command]
async fn market_install(app: State<'_, App>, id: String) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || json(Loom::open(&home).map_err(s)?.install_from_marketplace(&id, None).map_err(s)?.lock)).await
}

#[tauri::command]
async fn plugin_add_dir(app: State<'_, App>, dir: String) -> Res<Value> {
    json(loom(&app)?.plugins.install_dir(std::path::Path::new(&dir)).map_err(s)?.lock)
}

#[tauri::command]
async fn plugin_remove(app: State<'_, App>, id: String) -> Res<bool> {
    loom(&app)?.plugins.remove(&id).map_err(s)
}

// ---------------------------------------------------------------- settings

fn truthy(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes")
}

#[tauri::command]
async fn settings(app: State<'_, App>) -> Res<Value> {
    let l = loom(&app)?;
    Ok(json!({
        "nexus_api_key_set": l.config.nexus_api_key.is_some(),
        "nexus_session_set": l.config.nexus_cookies.is_some() && l.config.nexus_user_agent.is_some(),
        "launch_mode": l.config.launch_mode,
        "marketplace": l.config.marketplace.clone().unwrap_or_else(|| loom_core::marketplace::DEFAULT.into()),
        "mount_available": loom_core::launch::mount_available(),
        "agents_wizard_seen": l.config.agents_wizard_seen,
        "show_adult_images": l.config.show_adult_images,
        "keep_downloads": l.config.keep_downloads,
        "home": l.home(),
    }))
}

#[tauri::command]
async fn settings_set(app: State<'_, App>, key: String, value: Option<String>) -> Res<()> {
    let mut l = loom(&app)?;
    let v = value.filter(|v| !v.trim().is_empty());
    match key.as_str() {
        "nexus_api_key" => l.config.nexus_api_key = v,
        "nexus_cookies" => l.config.nexus_cookies = v,
        "nexus_user_agent" => l.config.nexus_user_agent = v,
        "launch_mode" => l.config.launch_mode = v.filter(|m| m != "auto"),
        "marketplace" => l.config.marketplace = v,
        "show_adult_images" => {
            l.config.show_adult_images = v.as_deref().is_some_and(truthy);
        }
        "keep_downloads" => l.config.keep_downloads = v.as_deref().is_some_and(truthy),
        _ => return Err(format!("unknown setting {key}")),
    }
    l.save_config().map_err(s)
}

// ---------------------------------------------------------------- AI agents

/// Every place agents run: this PC and each WSL distribution.
fn agent_places() -> Res<Vec<loom_core::agents::AgentEnv>> {
    loom_core::agents::environments(None).map_err(s)
}

/// The places to act on: the one named (`Windows`, `WSL: archlinux`), or all.
fn agent_places_named(location: Option<&str>) -> Res<Vec<loom_core::agents::AgentEnv>> {
    let mut all = agent_places()?;
    if let Some(l) = location {
        all.retain(|e| e.is_called(l));
    }
    Ok(all)
}

#[tauri::command]
async fn agents_list() -> Res<Value> {
    // Reading the WSL distributions starts them, which takes a while: off the
    // UI thread.
    blocking(|| {
        let mut out = Vec::new();
        for env in agent_places()? {
            out.extend(loom_core::agents::list(&env));
        }
        Ok(json!(out))
    })
    .await
}

/// Registers Loom in each agent; one result per agent and place so a failure
/// in one doesn't hide the others. The MCP server is this executable
/// (`… mcp`). Without a place named, agents are set up here always, and in
/// WSL where they're installed.
#[tauri::command]
async fn agents_setup(app: State<'_, App>, ids: Vec<String>, location: Option<String>) -> Res<Value> {
    let exe = std::env::current_exe().map_err(s)?;
    let mcp = loom_core::agents::McpCommand::for_exe(exe, &app.home);
    blocking(move || {
        let mut out = Vec::new();
        for env in agent_places_named(location.as_deref())? {
            let status = loom_core::agents::list(&env);
            for id in &ids {
                let here = status.iter().any(|a| a.id == id);
                if env.wsl.is_some() && !here && location.is_none() {
                    continue;
                }
                let r = match loom_core::agents::setup(&env, id, &mcp) {
                    Ok(r) => json!({ "id": id, "location": r.location, "ok": true, "report": r }),
                    Err(e) => json!({ "id": id, "location": env.label, "ok": false, "error": e.to_string() }),
                };
                out.push(r);
            }
        }
        Ok(Value::Array(out))
    })
    .await
}

#[tauri::command]
async fn agents_remove(id: String, location: Option<String>) -> Res<()> {
    blocking(move || {
        for env in agent_places_named(location.as_deref())? {
            loom_core::agents::remove(&env, &id).map_err(s)?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
async fn agents_export_skill(dir: String) -> Res<String> {
    loom_core::agents::export_skill(std::path::Path::new(&dir), false).map(|p| p.display().to_string()).map_err(s)
}

#[tauri::command]
async fn agents_wizard_seen(app: State<'_, App>) -> Res<()> {
    let mut l = loom(&app)?;
    l.config.agents_wizard_seen = true;
    l.save_config().map_err(s)
}

// ---------------------------------------------------------------- nexus

/// Downloads and installs an nxm:// link on a worker thread, reporting
/// `download-progress` and `download-finished`.
#[tauri::command]
async fn nxm_download(app: State<'_, App>, handle: AppHandle, url: String) -> Res<()> {
    let l = loom(&app)?;
    std::thread::spawn(move || {
        let mut last = 0u64;
        let h = handle.clone();
        let u = url.clone();
        let r = l.handle_nxm(&url, true, &mut |done, total| {
            if done - last >= 512 * 1024 || Some(done) == total {
                last = done;
                let _ = h.emit_to("ui", "download-progress", json!({ "url": u, "done": done, "total": total }));
            }
        });
        let _ = handle.emit_to(
            "ui",
            "download-finished",
            match r {
                Ok(d) => json!({ "url": url, "result": d }),
                Err(e) => json!({ "url": url, "error": e.to_string() }),
            },
        );
    });
    Ok(())
}

/// Searches a game's mods on Nexus Mods (anonymous GraphQL).
#[tauri::command]
async fn nexus_search(
    app: State<'_, App>,
    game: String,
    filter: Option<loom_core::nexus::SearchFilter>,
    count: Option<usize>,
) -> Res<Value> {
    let l = loom(&app)?;
    let filter = filter.unwrap_or_default();
    blocking(move || json(l.nexus_search_filtered(&game, &filter, count.unwrap_or(30)).map_err(s)?)).await
}

/// How many mods each category and each language has, for the filter panel.
#[tauri::command]
async fn nexus_facets(
    app: State<'_, App>,
    game: String,
    filter: Option<loom_core::nexus::SearchFilter>,
    hint: Option<String>,
) -> Res<Value> {
    let l = loom(&app)?;
    let filter = filter.unwrap_or_default();
    let hint = hint.unwrap_or_default();
    blocking(move || json(l.nexus_facets(&game, &filter, &hint).map_err(s)?)).await
}

/// A Nexus mod's page: README, requirements, tags and files.
#[tauri::command]
async fn nexus_mod(app: State<'_, App>, game: String, mod_id: u64) -> Res<Value> {
    let l = loom(&app)?;
    blocking(move || json(l.nexus_mod(&game, mod_id).map_err(s)?)).await
}

/// Downloads and installs a mod page URL (or nxm:// link) on a worker thread,
/// reporting progress under `key` like `nxm_download`.
#[tauri::command]
async fn nexus_url_download(
    app: State<'_, App>,
    handle: AppHandle,
    key: String,
    url: String,
    file_id: Option<u64>,
) -> Res<()> {
    let l = loom(&app)?;
    std::thread::spawn(move || {
        let mut last = 0u64;
        let h = handle.clone();
        let k = key.clone();
        let r = l.nexus_download_url(&url, file_id, true, &mut |done, total| {
            if done - last >= 512 * 1024 || Some(done) == total {
                last = done;
                let _ = h.emit_to("ui", "download-progress", json!({ "url": k, "done": done, "total": total }));
            }
        });
        let _ = handle.emit_to(
            "ui",
            "download-finished",
            match r {
                Ok(d) => json!({ "url": key, "result": d }),
                Err(e) => json!({ "url": key, "error": e.to_string() }),
            },
        );
    });
    Ok(())
}

/// `LOOM_START_PAGE` (docs screenshots, tests): the page to open first.
#[tauri::command]
fn start_page() -> Option<String> {
    std::env::var("LOOM_START_PAGE").ok().filter(|p| !p.is_empty())
}

#[tauri::command]
fn take_nxm(app: State<'_, App>) -> Vec<String> {
    std::mem::take(&mut *app.pending_nxm.lock().unwrap())
}

/// Makes Loom this user's `nxm://` handler (HKCU, no admin).
#[cfg(windows)]
#[tauri::command]
fn register_nxm() -> Res<String> {
    let exe = std::env::current_exe().map_err(s)?.display().to_string();
    let reg = |args: &[&str]| -> Res<()> {
        let out = std::process::Command::new("reg").args(args).output().map_err(s)?;
        if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()) }
    };
    let base = r"HKCU\Software\Classes\nxm";
    reg(&["add", base, "/ve", "/d", "URL:nxm", "/f"])?;
    reg(&["add", base, "/v", "URL Protocol", "/d", "", "/f"])?;
    reg(&["add", &format!(r"{base}\shell\open\command"), "/ve", "/d", &format!("\"{exe}\" \"%1\""), "/f"])?;
    Ok(format!("Loom ({exe}) now opens nxm:// links."))
}

/// Makes Loom this user's `nxm://` handler: a launcher entry that takes the
/// link (the one `scripts/install.sh` writes, or a new one), set as the
/// default for `x-scheme-handler/nxm` with `xdg-mime`. No root needed.
#[cfg(not(windows))]
#[tauri::command]
fn register_nxm() -> Res<String> {
    const ID: &str = "dev.loom.app.desktop";
    let exe = std::env::current_exe().map_err(s)?;
    let apps = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share")))
        .ok_or("HOME is not set")?
        .join("applications");
    let entry = apps.join(ID);
    let current = std::fs::read_to_string(&entry).unwrap_or_default();
    if !current.contains("x-scheme-handler/nxm") {
        std::fs::create_dir_all(&apps).map_err(s)?;
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Loom\nGenericName=Mod Manager\n\
             Exec=\"{}\" %u\nIcon=dev.loom.app\nTerminal=false\nCategories=Game;Utility;\n\
             MimeType=x-scheme-handler/nxm;\nStartupWMClass=loom-desktop\n",
            exe.display()
        );
        std::fs::write(&entry, text).map_err(s)?;
        let _ = std::process::Command::new("update-desktop-database").arg(&apps).output();
    }
    let out = std::process::Command::new("xdg-mime")
        .args(["default", ID, "x-scheme-handler/nxm"])
        .output()
        .map_err(|e| format!("xdg-mime could not run ({e}); install xdg-utils"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(format!("Loom ({}) now opens nxm:// links.", exe.display()))
}

fn nxm_args(args: impl IntoIterator<Item = String>) -> Vec<String> {
    args.into_iter().filter(|a| a.to_ascii_lowercase().starts_with("nxm://")).collect()
}

// ---------------------------------------------------------------- embedded browser

/// The Nexus webview, created on first use; `nxm://` navigations inside it are
/// handed to the UI instead of Windows.
fn nexus(window: &Window) -> tauri::Result<Webview> {
    static CREATE: Mutex<()> = Mutex::new(());
    let _guard = CREATE.lock().unwrap();
    if let Some(w) = window.get_webview("nexus") {
        return Ok(w);
    }
    let app = window.app_handle().clone();
    let nav_app = app.clone();
    let builder = WebviewBuilder::new("nexus", WebviewUrl::External(Url::parse(NEXUS_HOME).expect("url")))
        .background_color(tauri::window::Color(23, 27, 34, 255))
        .on_navigation(move |url| {
            if url.scheme().eq_ignore_ascii_case("nxm") {
                let _ = nav_app.emit_to("ui", "nxm", url.to_string());
                return false;
            }
            true
        })
        .on_page_load(move |_wv, payload| {
            if payload.event() == PageLoadEvent::Finished {
                let _ = app.emit_to("ui", "browser-nav", payload.url().to_string());
            }
        });
    window.add_child(builder, LogicalPosition::new(0.0, 0.0), LogicalSize::new(1.0, 1.0))
}

#[tauri::command]
async fn browser_show(window: Window, x: f64, y: f64, width: f64, height: f64) -> Res<()> {
    NEXUS_SHOWN.store(true, Ordering::Relaxed);
    let wv = nexus(&window).map_err(s)?;
    wv.set_position(LogicalPosition::new(x, y)).map_err(s)?;
    wv.set_size(LogicalSize::new(width, height)).map_err(s)?;
    wv.show().map_err(s)
}

#[tauri::command]
async fn browser_hide(window: Window) -> Res<()> {
    NEXUS_SHOWN.store(false, Ordering::Relaxed);
    window.get_webview("nexus").map_or(Ok(()), |w| w.hide().map_err(s))
}

#[tauri::command]
async fn browser_navigate(window: Window, url: String) -> Res<()> {
    let url = Url::parse(&url).map_err(s)?;
    nexus(&window).and_then(|w| w.navigate(url)).map_err(s)
}

#[tauri::command]
async fn browser_eval(window: Window, js: String) -> Res<()> {
    window.get_webview("nexus").map_or(Ok(()), |w| w.eval(&js).map_err(s))
}

// ---------------------------------------------------------------- nexus session

/// Checks what Nexus downloads will use (validating a saved key live).
#[tauri::command]
async fn nexus_status(app: State<'_, App>) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || json(Loom::open(&home).map_err(s)?.nexus_status().map_err(s)?)).await
}

/// Signs in with a guest browser window and saves that session.
///
/// The embedded webview is not a Nexus account: the site hands it
/// `nexusmods_session` while nobody is logged in. The user agent saved here
/// is the guest window's, which is the one the cookies were issued to.
#[tauri::command]
async fn nexus_login(app: State<'_, App>, force: Option<bool>) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || {
        let mut l = Loom::open(&home).map_err(s)?;
        let opts = loom_core::nexus::login::Options {
            force: force.unwrap_or(false),
            ..loom_core::nexus::login::Options::default()
        };
        let done = l.nexus_login(&opts).map_err(s)?;
        Ok(json!({
            "cookies": done.names.len(),
            "names": done.names,
            "has_session": true,
            "has_cf": done.has_clearance,
            "live": done.live,
            "renewed": done.renewed,
        }))
    })
    .await
}

/// Asks Cloudflare for a new clearance with the saved account. Does not open
/// the sign-in form.
#[tauri::command]
async fn nexus_renew(app: State<'_, App>) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || {
        let l = Loom::open(&home).map_err(s)?;
        let opts = loom_core::nexus::login::Options {
            timeout: Duration::from_secs(90),
            ..loom_core::nexus::login::Options::default()
        };
        let done = l.nexus_renew(&opts).map_err(s)?;
        Ok(json!({
            "cookies": done.names.len(),
            "names": done.names,
            "has_session": true,
            "has_cf": done.has_clearance,
            "live": done.live,
            "renewed": true,
        }))
    })
    .await
}

/// Forgets the captured browser session.
#[tauri::command]
async fn nexus_session_clear(app: State<'_, App>) -> Res<()> {
    let mut l = loom(&app)?;
    l.config.nexus_cookies = None;
    l.config.nexus_user_agent = None;
    l.save_config().map_err(s)
}

/// Asks Cloudflare whether the saved session still works. Does not read the
/// embedded webview and does not rewrite the cookies: that webview is a
/// different browser from the one that signed in.
#[tauri::command]
async fn nexus_session_refresh(app: State<'_, App>) -> Res<Value> {
    let home = app.home.clone();
    blocking(move || {
        let l = Loom::open(&home).map_err(s)?;
        let cookies = l.config.nexus_cookies.as_deref().unwrap_or("");
        let has_cf = cookies.split(';').any(|p| p.trim().starts_with("cf_clearance="));
        let has_session = l.config.nexus_cookies.is_some() && l.config.nexus_user_agent.is_some();
        let live = has_session && l.nexus_probe();
        Ok(json!({
            "has_session": has_session,
            "has_cf": has_cf,
            "live": live,
            "changed": false,
        }))
    })
    .await
}

/// Probes the saved session once a minute and logs when Cloudflare refuses it.
/// It never opens a browser: renewing is up to the user (Settings) or to a
/// download that needs it. Skipped while the Nexus page is showing.
async fn warm_tick(home: &std::path::Path) {
    if NEXUS_SHOWN.load(Ordering::Relaxed) {
        return;
    }
    let probe_home = home.to_owned();
    let warm =
        blocking(move || Ok(Loom::open(&probe_home).map(|l| l.nexus_probe()).unwrap_or(false))).await.unwrap_or(false);
    if warm {
        NEXUS_WARNED.store(false, Ordering::Relaxed);
        return;
    }
    if !NEXUS_WARNED.swap(true, Ordering::Relaxed) {
        eprintln!("nexus-warm: Cloudflare is refusing the saved session; sign in again in Settings");
    }
}

/// Kept so older UI builds do not error. The saved user agent belongs to the
/// browser that signed in; the app webview must not replace it.
#[tauri::command]
async fn ua_ping(app: State<'_, App>, user_agent: String) -> Res<()> {
    let _ = (app, user_agent);
    Ok(())
}

fn main() {
    let home = loom_core::paths::default_home();
    // `loom-desktop mcp`: AI agents start this executable as Loom's MCP
    // server (stdio), so the app needs no separate CLI to be agent-ready.
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        let code = match Loom::open(&home).map_err(s).and_then(|l| loom_mcp::serve_stdio(&l).map_err(s)) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("loom mcp: {e}");
                1
            }
        };
        std::process::exit(code);
    }
    // A panic in the app leaves no trace on Windows (no console), so it goes to the library's log.
    let panic_home = home.clone();
    std::panic::set_hook(Box::new(move |info| {
        let trace = std::backtrace::Backtrace::force_capture();
        loom_core::runlog::append(&panic_home.join("logs"), "desktop", &format!("panic: {info}\n{trace}"));
    }));
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            for url in nxm_args(argv) {
                let _ = app.emit_to("ui", "nxm", url);
            }
            if let Some(w) = app.get_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(App { home, pending_nxm: Mutex::new(nxm_args(std::env::args())) })
        .setup(|app| {
            // LOOM_WINDOW=x,y (tests, screenshots): open there without taking focus.
            let test_pos = std::env::var("LOOM_WINDOW").ok().and_then(|v| {
                let (x, y) = v.split_once(',')?;
                Some((x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?))
            });
            let mut builder = tauri::window::WindowBuilder::new(app, "main")
                .title("Loom")
                .inner_size(1280.0, 800.0)
                .min_inner_size(1024.0, 640.0)
                .background_color(tauri::window::Color(14, 16, 20, 255));
            if let Some((x, y)) = test_pos {
                builder = builder.position(x, y).focused(false);
            }
            let window = builder.build()?;
            let size = window.inner_size()?.to_logical::<f64>(window.scale_factor()?);
            window.add_child(
                WebviewBuilder::new("ui", WebviewUrl::App("index.html".into()))
                    .auto_resize()
                    .focused(test_pos.is_none()),
                LogicalPosition::new(0.0, 0.0),
                size,
            )?;
            // Watches the captured Nexus session while the app is open.
            let warm_home = app.state::<App>().home.clone();
            if Loom::open(&warm_home).map(|l| l.config.nexus_cookies.is_some()).unwrap_or(false) {
                tauri::async_runtime::spawn(async move {
                    let _ = tauri::async_runtime::spawn_blocking(|| std::thread::sleep(Duration::from_secs(30))).await;
                    loop {
                        warm_tick(&warm_home).await;
                        let _ =
                            tauri::async_runtime::spawn_blocking(|| std::thread::sleep(Duration::from_secs(60))).await;
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            library,
            available_games,
            game_add,
            game_overview,
            game_set_path,
            program_add,
            program_remove,
            disk_usage,
            downloads_clean,
            mods,
            mod_install,
            mod_set_enabled,
            mod_move,
            mod_remove,
            conflicts,
            load_order,
            plugin_set_active,
            plugin_move,
            load_order_sort,
            doctor,
            profile_switch,
            profile_create,
            overwrite_to_mod,
            launch,
            tools,
            tool_run,
            plugins,
            market_search,
            market_install,
            plugin_add_dir,
            plugin_remove,
            settings,
            settings_set,
            agents_list,
            agents_setup,
            agents_remove,
            agents_export_skill,
            agents_wizard_seen,
            nxm_download,
            nexus_search,
            nexus_facets,
            nexus_mod,
            nexus_url_download,
            take_nxm,
            start_page,
            register_nxm,
            browser_show,
            browser_hide,
            browser_navigate,
            browser_eval,
            nexus_status,
            nexus_login,
            nexus_renew,
            nexus_session_clear,
            nexus_session_refresh,
            ua_ping,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Loom");
}
