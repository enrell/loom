//! Signing in to Nexus Mods from a real browser.
//!
//! The CLI, the desktop app and the MCP server all use this. Launch Edge (or
//! Chrome) as a guest, let the user sign in, then read the cookies over the
//! DevTools protocol. A guest window is required: a normal throwaway profile
//! on this kind of PC imports the Windows account's Nexus session by itself.
//!
//! [`renew`] replays the saved account cookies into that same guest window
//! and loads the site, so Cloudflare can mint a new `cf_clearance` without a
//! password. The sign-in form is only for an account that is actually signed out.
//!
//! A real browser is what makes this dependable: Cloudflare mints
//! `cf_clearance` during an ordinary page load, and the embedded webview often
//! had not finished before Loom gave up.
//!
//! The browser's debugging port listens on the Windows loopback, which WSL
//! cannot reach, so inside WSL this hands the work to `loom.exe` on Windows,
//! which writes the same library.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};

use super::cdp::{Cdp, Cookie};
use crate::error::{Error, Result};

const SIGN_IN: &str = "https://users.nexusmods.com/auth/sign_in";
/// Where the account page answers "is anybody actually signed in".
const ACCOUNT_PAGE: &str = "https://users.nexusmods.com/account/security";
/// Loading a real page on `www` is what makes Cloudflare issue the clearance.
const CLEARANCE_PAGE: &str = "https://www.nexusmods.com/games";
const POLL: Duration = Duration::from_secs(2);
/// How often to say we are still waiting.
const HEARTBEAT: Duration = Duration::from_secs(30);

/// A captured browser session, not yet saved.
#[derive(Debug, Clone)]
pub struct Session {
    /// One `Cookie:` header value, ready for the library config.
    pub header: String,
    pub user_agent: String,
    /// Cookie names only. The values never leave the config.
    pub names: Vec<String>,
    pub has_clearance: bool,
}

/// What a login achieved, for the CLI and the MCP tool.
#[derive(Debug, Clone, Serialize)]
#[allow(clippy::struct_excessive_bools)] // a report: each flag is an independent fact
pub struct Login {
    pub names: Vec<String>,
    pub user_agent: String,
    /// Whether the browser held a Cloudflare clearance.
    pub has_clearance: bool,
    /// Whether the saved session still passes Cloudflare right now.
    pub live: bool,
    /// True when this ran in WSL and the Windows build did the work.
    pub delegated: bool,
    /// True when the saved account was reused and no password was asked for.
    pub renewed: bool,
}

/// How the caller wants the browser to behave.
#[derive(Debug, Clone)]
pub struct Options {
    /// How long to wait for the user to sign in.
    pub timeout: Duration,
    /// Use this browser instead of looking for one.
    pub browser: Option<PathBuf>,
    /// Leave the browser open at the end, for a retry in the same window.
    pub keep_open: bool,
    /// Open the sign-in form even when an account is already saved.
    /// A clearance refresh never asks for the password; this is how a
    /// different account is signed in.
    pub force: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { timeout: Duration::from_secs(360), browser: None, keep_open: false, force: false }
    }
}

/// The account cookie is still in the jar, but the account page says nobody
/// is signed in. Callers that were only refreshing a clearance should ask the
/// user to sign in; [`crate::nexus::Loom::nexus_login`] does that itself.
pub fn account_signed_out(err: &Error) -> bool {
    matches!(err, Error::Invalid(message) if message.contains("saved Nexus account is signed out"))
}

/// Signs in and returns the session. The caller saves it.
pub fn capture(opts: &Options) -> Result<Session> {
    // The browser has to be a Windows one, and its debugging port only listens
    // on the Windows loopback. Inside WSL, let the Windows build do the work.
    if crate::wsl::inside() {
        return from_wsl(opts, "login");
    }
    run_browser(opts, |browser, port| capture_with(browser, port, opts))
}

/// Mints a new Cloudflare clearance from the saved account cookies. Does not
/// open the sign-in form. Fails with [`account_signed_out`] when the account
/// itself is no longer signed in.
pub fn renew(opts: &Options, cookie_header: &str) -> Result<Session> {
    if crate::wsl::inside() {
        return from_wsl(opts, "renew");
    }
    let planted = cookies_to_plant(cookie_header)?;
    run_browser(opts, |browser, port| renew_with(browser, port, opts, &planted))
}

/// Account cookies worth putting into a fresh guest window.
///
/// `cf_clearance` and `__cf_bm` are left out: those are the cookies that
/// expired, and planting a dead clearance stops the browser from being issued
/// a new one. The header's values are not logged.
pub(crate) fn cookies_to_plant(header: &str) -> Result<Vec<(String, String)>> {
    let planted: Vec<(String, String)> = parse_header(header)
        .into_iter()
        .filter(|(name, value)| !value.is_empty() && !matches!(name.as_str(), "cf_clearance" | "__cf_bm"))
        .collect();
    if !planted.iter().any(|(name, _)| name == "nexusmods_session") {
        return Err(Error::invalid("saved Nexus cookies have no account session; sign in with `loom nexus login`"));
    }
    Ok(planted)
}

fn run_browser<T>(opts: &Options, body: impl FnOnce(&mut Browser, u16) -> Result<T>) -> Result<T> {
    let exe = match &opts.browser {
        Some(p) => p.clone(),
        None => find_browser().ok_or_else(|| {
            Error::Invalid(
                "no browser found to sign in with: install Edge or Chrome, or pass \
                 `--browser <path to the .exe>`"
                    .into(),
            )
        })?,
    };

    let profile = std::env::temp_dir().join(format!("loom-login-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&profile);
    if let Err(e) = prepare_profile(&profile) {
        let _ = std::fs::remove_dir_all(&profile);
        return Err(e);
    }

    let port = free_port()?;
    let mut browser = Browser::launch(&exe, &profile, port)?;
    let outcome = body(&mut browser, port);

    if opts.keep_open {
        // Hand the window to the user and stop owning it. The profile goes with
        // the window, so say where it is.
        eprintln!("browser left open, profile at {}", profile.display());
        std::mem::forget(browser);
    } else {
        // The browser holds the profile open until it exits; `drop` kills it.
        drop(browser);
        let _ = std::fs::remove_dir_all(&profile);
    }
    outcome
}

/// Signs in through `loom.exe`, for the copy of Loom running inside WSL.
/// `command` is `login` or `renew`.
fn from_wsl(opts: &Options, command: &str) -> Result<Session> {
    let exe = windows_loom().ok_or_else(|| {
        Error::Invalid(
            "signing in needs a Windows browser, and its debugging port is not reachable from \
             WSL: install Loom on Windows first (run scripts/install.ps1 there, or \
             `just install-windows` from WSL) and try again"
                .into(),
        )
    })?;
    let mut cmd = Command::new(&exe);
    cmd.arg("nexus").arg(command).arg("--timeout").arg(opts.timeout.as_secs().to_string());
    if let Some(b) = &opts.browser {
        cmd.arg("--browser").arg(b);
    }
    if opts.keep_open {
        cmd.arg("--keep-open");
    }
    // `renew` has no password form to force open. Only login understands this.
    if opts.force && command == "login" {
        cmd.arg("--force");
    }
    // The Windows side reports what it captured; relay it so the user sees the
    // same progress they would from a Windows terminal.
    let status = cmd
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| Error::Network(format!("could not run {}: {e}", exe.display())))?;
    if !status.success() {
        return Err(Error::Network(format!(
            "{} nexus {command} failed (exit {})",
            exe.display(),
            status.code().unwrap_or(-1)
        )));
    }
    // The Windows build wrote the library. Read it back, and split the header
    // into names so the report matches a local run.
    let loom = crate::library::Loom::open_default().map_err(|e| Error::Network(e.to_string()))?;
    let header = loom.config.nexus_cookies.clone().unwrap_or_default();
    let user_agent = loom.config.nexus_user_agent.clone().unwrap_or_default();
    if header.trim().is_empty() || user_agent.trim().is_empty() {
        return Err(Error::Network("the Windows sign-in did not save a session".into()));
    }
    let pairs = parse_header(&header);
    Ok(Session {
        has_clearance: pairs.iter().any(|(n, _)| n == "cf_clearance"),
        names: pairs.into_iter().map(|(n, _)| n).collect(),
        header,
        user_agent,
    })
}

/// Where Loom is installed on Windows, for the WSL hand-off.
///
/// WSL does not set `LOCALAPPDATA`. Ask `cmd.exe` for it, then look at the
/// same path under `/mnt/<drive>`, which is what this process can execute.
fn windows_loom() -> Option<PathBuf> {
    let mut locals = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        locals.push(PathBuf::from(local));
    }
    if crate::wsl::inside()
        && let Some(local) = windows_local_app_data()
    {
        locals.push(local);
    }
    for local in locals {
        let exe = local.join("Programs").join("Loom").join("loom.exe");
        if exe.is_file() {
            return Some(exe);
        }
        let mounted = crate::wsl::to_linux(&exe);
        if mounted != exe && mounted.is_file() {
            return Some(mounted);
        }
    }
    None
}

/// `C:\Users\<name>\AppData\Local`, from the Windows side.
fn windows_local_app_data() -> Option<PathBuf> {
    let out = Command::new("cmd.exe").args(["/d", "/c", "echo %LOCALAPPDATA%"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let path = text.lines().next()?.trim().trim_end_matches('\r');
    if path.is_empty() || path.contains('%') {
        return None;
    }
    Some(PathBuf::from(path))
}

// ---------------------------------------------------------------- the browser

/// Skips Edge's first-run import.
///
/// A new `--user-data-dir` is not a clean room. Unless a policy says
/// otherwise, Edge imports cookies from the default browser on first launch
/// (`ImportCookies`), and a Windows account can sign that profile in and sync
/// it. `--no-first-run` does not stop either one, which is how a throwaway
/// window shows up already on the user's Nexus account. The sentinel is
/// Chromium's "first run already happened"; the preferences tell Edge the
/// welcome flow was seen and that nothing should be imported. Sync is also
/// disabled on the command line.
fn prepare_profile(profile: &Path) -> Result<()> {
    let default_dir = profile.join("Default");
    std::fs::create_dir_all(&default_dir)
        .map_err(|e| Error::Network(format!("could not prepare the browser profile: {e}")))?;
    for (path, body) in [
        (profile.join("First Run"), ""),
        (profile.join("Local State"), PROFILE_LOCAL_STATE),
        (profile.join("initial_preferences"), PROFILE_INITIAL_PREFERENCES),
        (default_dir.join("Preferences"), PROFILE_PREFERENCES),
    ] {
        std::fs::write(&path, body)
            .map_err(|e| Error::Network(format!("could not prepare the browser profile: {e}")))?;
    }
    Ok(())
}

const PROFILE_LOCAL_STATE: &str = r#"{
  "fre": { "has_user_seen_fre": true },
  "browser": { "has_seen_welcome_page": true }
}
"#;

const PROFILE_INITIAL_PREFERENCES: &str = r#"{
  "distribution": {
    "skip_first_run_ui": true,
    "import_bookmarks": false,
    "import_history": false,
    "import_home_page": false,
    "import_search_engine": false,
    "import_autofill_form_data": false,
    "import_saved_passwords": false,
    "import_cookies": false,
    "suppress_first_run_default_browser_prompt": true,
    "make_chrome_default_for_user": false
  },
  "sync_promo": { "show_on_first_run_allowed": false }
}
"#;

const PROFILE_PREFERENCES: &str = r#"{
  "browser": { "has_seen_welcome_page": true },
  "fre": { "has_user_seen_fre": true },
  "credentials_enable_service": false,
  "credentials_enable_autosignin": false,
  "profile": { "password_manager_enabled": false },
  "signin": { "allowed": false },
  "sync": { "requested": false }
}
"#;

/// A running browser, killed when this value drops.
struct Browser(Child);

impl Browser {
    fn launch(exe: &Path, profile: &Path, port: u16) -> Result<Self> {
        let child = Command::new(exe)
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg(format!("--remote-debugging-port={port}"))
            .args(["--no-first-run", "--no-default-browser-check", "--disable-sync", "--guest"])
            // One flag: a second `--disable-features` replaces the first.
            // Implicit sign-in is how a Windows account walks into a new profile.
            // `--guest` is what stops the rest: Edge will import cookies and
            // autosubmit a saved password into a profile that has never been
            // opened, and the first-run sentinel does not stop it. A guest
            // window has no vault and no import. The cookies we read live only
            // as long as this window does.
            .arg("--disable-features=msEdgeWelcomePage,msEdgeFirstRunExperience,msImplicitSignin,ImplicitSignin")
            .args(["--window-size=1440,900", "--window-position=40,40"])
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::Network(format!("could not start {}: {e}", exe.display())))?;
        Ok(Self(child))
    }

    fn close(&mut self) {
        // Chromium spawns helpers; kill the tree or the profile stays locked.
        #[cfg(windows)]
        let _ = Command::new("taskkill")
            .args(["/pid", &self.0.id().to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        #[cfg(not(windows))]
        {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.close();
    }
}

/// Edge, then Chrome: the browsers that speak the DevTools protocol we drive.
fn find_browser() -> Option<PathBuf> {
    const CANDIDATES: &[&str] = &["Microsoft/Edge/Application/msedge.exe", "Google/Chrome/Application/chrome.exe"];
    if let Some(p) = explicit_browser() {
        return Some(p);
    }
    if crate::library::native_linux() {
        // Chromium-based browsers speak the same DevTools protocol.
        const LINUX: &[&str] = &[
            "chromium",
            "google-chrome-stable",
            "google-chrome",
            "brave",
            "brave-browser",
            "microsoft-edge-stable",
            "vivaldi-stable",
        ];
        let path = std::env::var_os("PATH")?;
        return LINUX.iter().find_map(|name| std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file()));
    }
    let roots = [std::env::var_os("PROGRAMFILES"), std::env::var_os("PROGRAMFILES(X86)")]
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    roots.iter().flat_map(|root| CANDIDATES.iter().map(move |rel| root.join(rel))).find(|path| path.is_file())
}

/// `$LOOM_BROWSER`, for a browser that lives somewhere unusual.
fn explicit_browser() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("LOOM_BROWSER")?);
    path.is_file().then_some(path)
}

/// A port the browser will be able to bind: ask the OS, then let go.
fn free_port() -> Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|e| Error::Network(format!("could not find a free port: {e}")))?;
    let port = listener.local_addr().map_err(|e| Error::Network(format!("could not find a free port: {e}")))?.port();
    drop(listener);
    Ok(port)
}

// ---------------------------------------------------------------- the flow

fn capture_with(browser: &mut Browser, port: u16, opts: &Options) -> Result<Session> {
    let mut cdp = connect(browser, port, Duration::from_secs(30))?;
    cdp.send("Page.enable", json!({}))?;
    cdp.send("Network.enable", json!({}))?;
    // Without this the page's execution context is never registered, and
    // Runtime.evaluate — the only way to read the page — fails outright.
    cdp.send("Runtime.enable", json!({}))?;
    // Nothing on a sign-in page should reach the disk.
    cdp.send("Browser.setDownloadBehavior", json!({ "behavior": "deny" }))?;

    note("a guest window opened; your own browser is untouched, and saved passwords are not filled in");
    cdp.send("Page.navigate", json!({ "url": SIGN_IN }))?;
    // Wait for the form to render before saying anything: telling someone to
    // type into a window that has not drawn its inputs yet helps nobody.
    let _ = wait_for(&mut cdp, Duration::from_secs(30), |cdp| Ok(form_ready(cdp)), "the sign-in form to load");
    note(&format!(
        "sign in at {SIGN_IN} in that window (waiting up to {}s); there is nothing to click here \
         afterwards, the session is captured on its own",
        opts.timeout.as_secs()
    ));
    wait_described(&mut cdp, opts.timeout, &mut signed_in, where_it_is, "you to sign in on nexusmods.com")?;

    // The form is only a hint. Edge can carry an account into a fresh profile
    // by itself, and the site hands a session cookie to anonymous visitors, so
    // "something looked like a sign-in" is not the same as an account. The
    // account page is where that question is actually answered.
    cdp.send("Page.navigate", json!({ "url": ACCOUNT_PAGE }))?;
    match wait_for(
        &mut cdp,
        Duration::from_secs(30),
        |cdp| Ok(account_signed_in(cdp)),
        "the account page to confirm the sign-in",
    ) {
        Ok(()) => {}
        // The window going away is not "you are not signed in".
        Err(e @ Error::Network(_)) => return Err(e),
        Err(_) => {
            let seen = where_it_is(&mut cdp);
            return Err(Error::Invalid(format!(
                "the browser is not signed in to Nexus Mods — sign in in that window and try again{seen}"
            )));
        }
    }
    note("signed in");

    // Cloudflare only hands out `cf_clearance` when it challenges, and a real
    // browser is trusted enough to never be challenged — so most of the time
    // there is no clearance to wait for. Load www anyway (a challenge may show
    // up), give it a moment, and carry on either way: whether the saved
    // session actually gets through is what `nexus_probe` answers afterwards.
    note(&format!("loading {CLEARANCE_PAGE}"));
    cdp.send("Page.navigate", json!({ "url": CLEARANCE_PAGE }))?;
    dismiss_consent(&mut cdp);
    let _ = wait_for(
        &mut cdp,
        Duration::from_secs(25),
        |cdp| Ok(has_clearance_cookie(cdp)? && !on_challenge(cdp)),
        "Cloudflare issuing a clearance",
    );
    finish_session(&mut cdp, "the sign-in did not produce a session cookie")
}

fn renew_with(browser: &mut Browser, port: u16, opts: &Options, planted: &[(String, String)]) -> Result<Session> {
    let mut cdp = connect(browser, port, Duration::from_secs(30))?;
    cdp.send("Page.enable", json!({}))?;
    cdp.send("Network.enable", json!({}))?;
    cdp.send("Runtime.enable", json!({}))?;
    cdp.send("Browser.setDownloadBehavior", json!({ "behavior": "deny" }))?;

    note(
        "a guest window opened; your own browser is untouched. Renewing Cloudflare's clearance \
         with the saved Nexus account — if a check appears, complete it in that window. There is \
         no password to type",
    );
    for (name, value) in planted {
        cdp.set_cookie(name, value)?;
    }
    note(&format!("loading {CLEARANCE_PAGE}"));
    cdp.send("Page.navigate", json!({ "url": CLEARANCE_PAGE }))?;
    dismiss_consent(&mut cdp);
    // A dead clearance was not planted, so a real browser gets a new one when
    // Cloudflare challenges. A trusted browser may load the page with no
    // challenge at all; either way, stop once the interstitial is gone.
    if let Err(e) = wait_described(&mut cdp, opts.timeout, &mut page_ready, where_it_is, "the site to finish loading")
        && (matches!(e, Error::Network(_)) || on_challenge(&mut cdp))
    {
        return Err(e);
    }

    cdp.send("Page.navigate", json!({ "url": ACCOUNT_PAGE }))?;
    match wait_for(
        &mut cdp,
        Duration::from_secs(30),
        |cdp| Ok(account_signed_in(cdp)),
        "the account page to confirm the saved sign-in",
    ) {
        Ok(()) => {}
        Err(e @ Error::Network(_)) => return Err(e),
        Err(_) => {
            return Err(Error::invalid("the saved Nexus account is signed out; sign in again with `loom nexus login`"));
        }
    }
    note("the saved account is still signed in");

    if !has_clearance_cookie(&mut cdp)? {
        note(&format!("loading {CLEARANCE_PAGE}"));
        cdp.send("Page.navigate", json!({ "url": CLEARANCE_PAGE }))?;
        dismiss_consent(&mut cdp);
        let _ = wait_for(
            &mut cdp,
            Duration::from_secs(25),
            |cdp| Ok(has_clearance_cookie(cdp)? && !on_challenge(cdp)),
            "Cloudflare issuing a clearance",
        );
    }
    finish_session(&mut cdp, "the renewed session has no account cookie")
}

/// Reads the user agent and the Nexus cookies after a page has settled.
fn finish_session(cdp: &mut Cdp, missing_session: &str) -> Result<Session> {
    let user_agent = cdp
        .eval("navigator.userAgent")
        .ok()
        .and_then(|v| v.get("value").and_then(|v| v.as_str()).map(str::to_owned))
        .filter(|ua| !ua.trim().is_empty())
        .unwrap_or_default();

    let cookies = usable(&cdp.cookies()?);
    if !cookies.iter().any(|c| c.name == "nexusmods_session") {
        return Err(Error::Network(missing_session.into()));
    }
    if user_agent.is_empty() {
        return Err(Error::Network("could not read the browser's user agent; the clearance is bound to it".into()));
    }

    Ok(Session {
        header: header_of(&cookies),
        names: cookies.iter().map(|c| c.name.clone()).collect(),
        has_clearance: cookies.iter().any(|c| c.name == "cf_clearance"),
        user_agent,
    })
}

/// The games page has loaded and is not sitting on a Cloudflare interstitial.
#[allow(clippy::unnecessary_wraps)] // the shape `wait_described` polls
fn page_ready(cdp: &mut Cdp) -> Result<bool> {
    if on_challenge(cdp) {
        return Ok(false);
    }
    let href = cdp
        .eval("location.href")
        .ok()
        .and_then(|v| v.get("value").and_then(|v| v.as_str()).map(str::to_owned))
        .unwrap_or_default();
    if href.is_empty() || href == "about:blank" {
        return Ok(false);
    }
    let ready = cdp
        .eval("document.readyState === 'complete'")
        .ok()
        .and_then(|v| v.get("value").and_then(Value::as_bool))
        .unwrap_or(false);
    Ok(ready)
}

/// Tells the user what is happening: this waits on a person, for minutes.
fn note(message: &str) {
    eprintln!("loom: {message}");
}

/// What the browser is showing right now, for the heartbeat.
fn where_it_is(cdp: &mut Cdp) -> String {
    let page = match cdp.eval("location.href") {
        Ok(v) => v.get("value").and_then(|v| v.as_str()).unwrap_or("(no url)").to_owned(),
        Err(e) => format!("(page unreadable: {e})"),
    };
    let names: Vec<String> = cdp.cookies().unwrap_or_default().iter().map(|c| c.name.clone()).collect();
    format!(" — at {page}; cookies: {}", if names.is_empty() { "none".into() } else { names.join(", ") })
}

/// Whether the browser is really signed in.
///
/// Two signals, either is enough to *go and check*. Neither one saves a
/// session; the account page does that.
///
/// * a `POST` to `/auth/sign_in` came back as a redirect — a wrong password is
///   a 200 with the form redrawn, and loading the page is a GET; and
/// * the page left `/auth/` on a nexusmods.com host, with a session cookie.
///
/// The cookie alone proves nothing: the site hands one to anonymous visitors.
fn signed_in(cdp: &mut Cdp) -> Result<bool> {
    let events = cdp.take_events();
    log_responses(cdp, &events);
    // The sign-in is the form being *posted* and the site redirecting. Loading
    // the page is a GET that is also a 200 on the same URL.
    let posted_ok = events.iter().any(|e| {
        if e.get("method").and_then(Value::as_str) != Some("Network.responseReceived") {
            return false;
        }
        let status = e.pointer("/params/response/status").and_then(Value::as_u64).unwrap_or(0);
        // The page POSTs this same URL while it loads, and a wrong password
        // redraws the form. Both come back 200. Success is the redirect.
        if !(300..400).contains(&status) {
            return false;
        }
        let Some((method, url)) = cdp.request_of(e) else { return false };
        is_sign_in_post(&method, &url)
    });
    if posted_ok && cdp.cookies()?.iter().any(|c| c.name == "nexusmods_session") {
        note("the site accepted a sign-in; checking the account page");
        return Ok(true);
    }

    if !cdp.cookies()?.iter().any(|c| c.name == "nexusmods_session") {
        return Ok(false);
    }
    // Read the host too: mid-navigation the page can still be `about:blank`,
    // whose pathname says nothing about signing in.
    let (host, path) = cdp
        .eval("location.hostname + '\\n' + location.pathname")
        .ok()
        .and_then(|v| v.get("value").and_then(|v| v.as_str()).map(str::to_owned))
        .and_then(|s| s.split_once('\n').map(|(h, p)| (h.to_owned(), p.to_owned())))
        .unwrap_or_default();
    let on_nexus = host.eq_ignore_ascii_case("nexusmods.com") || host.to_ascii_lowercase().ends_with(".nexusmods.com");
    let signed_in = on_nexus && !path.contains("sign_in") && !path.contains("register");
    if signed_in {
        note("the page left the sign-in form; checking the account page");
    }
    Ok(signed_in)
}

/// The form posts to `/auth/sign_in`. Loading that page is a GET of the same
/// URL, and the page also talks to other `/auth/` and `/login` paths, so the
/// method and the path both have to match.
fn is_sign_in_post(method: &str, url: &str) -> bool {
    if !method.eq_ignore_ascii_case("POST") {
        return false;
    }
    let Some((host, path)) = url_host_path(url) else { return false };
    host.eq_ignore_ascii_case("users.nexusmods.com") && path.eq_ignore_ascii_case("auth/sign_in")
}

/// Host and path of an absolute URL, without userinfo, port, query or fragment.
fn url_host_path(url: &str) -> Option<(&str, &str)> {
    let rest = url.split_once("://")?.1;
    let (hostport, pathq) = rest.split_once('/').unwrap_or((rest, ""));
    let host = hostport.rsplit_once('@').map_or(hostport, |(_, host)| host);
    let host = host.split_once(':').map_or(host, |(host, _)| host);
    let path = pathq.split(['?', '#']).next().unwrap_or("");
    Some((host, path.trim_end_matches('/')))
}

/// Whether a URL is worth printing while working out which request is the
/// sign-in. Wider than [`is_sign_in_post`] on purpose.
fn looks_like_auth_url(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    u.contains("sign_in") || u.contains("signin") || u.contains("/auth/") || u.contains("/login")
}

/// `LOOM_LOG_NETWORK=1` prints the responses that look like a sign-in, which
/// is how the flow was worked out in the first place.
fn log_responses(cdp: &Cdp, events: &[Value]) {
    if std::env::var_os("LOOM_LOG_NETWORK").is_none() {
        return;
    }
    for e in events {
        if e.get("method").and_then(Value::as_str) != Some("Network.responseReceived") {
            continue;
        }
        let status = e.pointer("/params/response/status").and_then(Value::as_u64);
        let url = e.pointer("/params/response/url").and_then(Value::as_str);
        let (Some(status), Some(url)) = (status, url) else { continue };
        let method = cdp.request_of(e).map_or_else(|| "?".into(), |(m, _)| m);
        // The query can carry a token. The path is enough to see which call it was.
        let path = url.split(['?', '#']).next().unwrap_or(url);
        if method.eq_ignore_ascii_case("POST") || looks_like_auth_url(url) {
            eprintln!("loom: sign-in request -> {method} {status} {path}");
        }
    }
}

/// Whether the sign-in form is on the page, so there is something to type into.
fn form_ready(cdp: &mut Cdp) -> bool {
    cdp.eval("!!document.querySelector('input[type=password]') && document.querySelectorAll('input').length >= 2")
        .ok()
        .and_then(|v| v.get("value").and_then(Value::as_bool))
        .unwrap_or(false)
}

/// Whether the account page shows an account rather than a sign-in form. This
/// is the only check that cannot be fooled by the session cookie the site
/// hands to everybody.
fn account_signed_in(cdp: &mut Cdp) -> bool {
    // Anonymous visitors are 302'd to `/auth/sign_in` and never stay on
    // `/account`. The security page has its own password fields (to change
    // it), so "a password input exists" cannot mean "not signed in". The
    // sign-in form's id is what distinguishes a page that only looked like
    // it for a moment mid-redirect.
    cdp.eval(
        r##"(() => {
            const host = (location.hostname || "").toLowerCase();
            const path = (location.pathname || "").toLowerCase();
            if (host !== "users.nexusmods.com" || !path.startsWith("/account")) return false;
            if (document.readyState !== "complete") return false;
            return !document.querySelector("#new_user, form[action*='sign_in']");
        })()"##,
    )
    .ok()
    .and_then(|v| v.get("value").and_then(Value::as_bool))
    .unwrap_or(false)
}
/// The page's title, or None when it cannot be read.
fn page_title(cdp: &mut Cdp) -> Option<String> {
    cdp.eval("document.title").ok().and_then(|v| v.get("value").and_then(|v| v.as_str()).map(str::to_owned))
}

/// Whether the browser is sitting on a Cloudflare interstitial. A clearance
/// cookie from a challenge that never finished is not a clearance.
fn on_challenge(cdp: &mut Cdp) -> bool {
    page_title(cdp).is_some_and(|t| {
        let t = t.to_ascii_lowercase();
        t.contains("just a moment") || t.contains("um momento") || t.contains("attention required")
    })
}

fn has_clearance_cookie(cdp: &mut Cdp) -> Result<bool> {
    Ok(cdp.cookies()?.iter().any(|c| c.name == "cf_clearance"))
}

/// Dismisses the site's consent dialog, which a fresh profile always gets and
/// which can cover the Cloudflare challenge.
fn dismiss_consent(cdp: &mut Cdp) {
    let clicked = cdp
        .eval(
            // The selector contains `"#`, so this needs `r##`.
            r##"(() => {
                const btn = document.querySelector("#CybotCookiebotDialogBodyButtonDecline")
                    || [...document.querySelectorAll("button")]
                        .find((b) => (b.textContent || "").trim() === "Deny");
                if (!btn) return false;
                btn.click();
                return true;
            })()"##,
        )
        .ok()
        .and_then(|v| v.get("value").and_then(serde_json::Value::as_bool))
        .unwrap_or(false);
    if clicked {
        note("consent dialog dismissed");
    }
}

/// The cookies worth replaying against nexusmods.com.
///
/// The order matters: a `Cookie:` header naming the same cookie twice is
/// ambiguous, and Cloudflare issues `cf_clearance` per host. The narrower path
/// goes first so the `www` clearance wins over the site-wide one.
pub(crate) fn usable(cookies: &[Cookie]) -> Vec<Cookie> {
    let mut kept: Vec<Cookie> = cookies
        .iter()
        .filter(|c| {
            let d = c.domain.trim_start_matches('.').to_ascii_lowercase();
            d == "nexusmods.com" || d.ends_with(".nexusmods.com")
        })
        .cloned()
        .collect();
    kept.sort_by(|a, b| b.path.len().cmp(&a.path.len()).then(a.name.cmp(&b.name)));
    let mut seen = std::collections::HashSet::new();
    kept.retain(|c| seen.insert(c.name.clone()));
    kept
}

/// Joins the cookies into one `Cookie:` header value.
fn header_of(cookies: &[Cookie]) -> String {
    cookies.iter().map(|c| format!("{}={}", c.name, c.value)).collect::<Vec<_>>().join("; ")
}

/// Splits a `Cookie:` header back into pairs.
fn parse_header(header: &str) -> Vec<(String, String)> {
    header
        .split(';')
        .filter_map(|piece| {
            let (name, value) = piece.trim().split_once('=')?;
            Some((name.to_owned(), value.to_owned()))
        })
        .collect()
}

/// Waits for `ready`, telling the user what is being waited for.
fn wait_for<F>(cdp: &mut Cdp, limit: Duration, mut ready: F, what: &str) -> Result<()>
where
    F: FnMut(&mut Cdp) -> Result<bool>,
{
    wait_described(cdp, limit, &mut ready, |_| String::new(), what)
}

/// [`wait_for`], but every heartbeat also reports what the browser actually
/// shows. Waiting on a person for minutes with no output looks like a hang, and
/// "still waiting" with no evidence is not enough to debug anything.
fn wait_described<F, D>(cdp: &mut Cdp, limit: Duration, ready: &mut F, describe: D, what: &str) -> Result<()>
where
    F: FnMut(&mut Cdp) -> Result<bool>,
    D: Fn(&mut Cdp) -> String,
{
    let started = Instant::now();
    let deadline = started + limit;
    let mut next_beat = started + HEARTBEAT;
    // A browser that goes away is not a browser that is still thinking. Without
    // this, a closed window looks exactly like a slow one and the command burns
    // its whole timeout saying nothing.
    let mut failures: u32 = 0;
    loop {
        match ready(cdp) {
            Ok(true) => return Ok(()),
            Ok(false) => failures = 0,
            Err(e) => {
                failures += 1;
                if failures >= 5 {
                    return Err(Error::Network(format!(
                        "lost contact with the browser while waiting for {what}: {e}. Leave the \
                         window open until the command finishes."
                    )));
                }
            }
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(Error::Invalid(format!("gave up after {}s waiting for {what}", limit.as_secs())));
        }
        // Waiting on a person for minutes with no output looks like a hang.
        if now >= next_beat {
            let seen = describe(cdp);
            note(&format!("still waiting for {what} ({}s so far){seen}", now.duration_since(started).as_secs()));
            next_beat = now + HEARTBEAT;
        }
        std::thread::sleep(POLL);
    }
}

/// Waits for the debugging port, then connects to the page.
fn connect(browser: &mut Browser, port: u16, limit: Duration) -> Result<Cdp> {
    let deadline = Instant::now() + limit;
    let url = format!("http://127.0.0.1:{port}/json/list");
    while Instant::now() < deadline {
        if let Some(cdp) = page_target(&url).and_then(|page| Cdp::connect(&page).ok()) {
            return Ok(cdp);
        }
        if let Ok(Some(status)) = browser.0.try_wait() {
            return Err(Error::Network(format!("the browser closed before the sign-in window opened ({status})")));
        }
        std::thread::sleep(Duration::from_millis(400));
    }
    Err(Error::Network("the browser never opened its debugging port".into()))
}

/// The first page target, and the socket to drive it.
fn page_target(list_url: &str) -> Option<String> {
    let body = ureq::get(list_url).call().ok()?.into_body().read_to_string().ok()?;
    let targets: Vec<serde_json::Value> = serde_json::from_str(&body).ok()?;
    targets
        .iter()
        .find(|t| t.get("type").and_then(|v| v.as_str()) == Some("page"))
        .and_then(|t| t.get("webSocketDebuggerUrl"))
        .and_then(|v| v.as_str())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(name: &str, domain: &str, path: &str, value: &str) -> Cookie {
        Cookie {
            name: name.into(),
            value: value.into(),
            domain: domain.into(),
            path: if path.is_empty() { "/".into() } else { path.into() },
        }
    }

    #[test]
    fn other_sites_are_left_out() {
        let kept = usable(&[
            cookie("cf_clearance", ".nexusmods.com", "/", "keep"),
            cookie("tracking", ".somewhere-else.com", "/", "drop"),
        ]);
        assert_eq!(kept.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["cf_clearance"]);
    }

    #[test]
    fn a_cookie_of_the_same_name_appears_once() {
        let kept = usable(&[
            cookie("nexusmods_session", "users.nexusmods.com", "/", "sess"),
            cookie("nexusmods_session", ".nexusmods.com", "/", "sess"),
        ]);
        assert_eq!(kept.len(), 1, "a Cookie header cannot name a cookie twice");
    }

    #[test]
    fn the_narrower_scope_wins() {
        let kept = usable(&[
            cookie("cf_clearance", ".nexusmods.com", "/", "broad"),
            cookie("cf_clearance", "www.nexusmods.com", "/download", "narrow"),
        ]);
        assert_eq!(kept[0].value, "narrow");
    }

    #[test]
    fn the_report_names_cookies_without_revealing_them() {
        let session = Session {
            header: "cf_clearance=secret-value".into(),
            user_agent: "Mozilla/5.0".into(),
            names: vec!["cf_clearance".into()],
            has_clearance: true,
        };
        let report = serde_json::to_string(&Login {
            names: session.names,
            user_agent: session.user_agent,
            has_clearance: session.has_clearance,
            live: true,
            delegated: false,
            renewed: false,
        })
        .unwrap();
        assert!(report.contains("cf_clearance"));
        assert!(!report.contains("secret-value"), "cookie values must never be reported");
    }

    #[test]
    fn renewal_plants_the_account_and_drops_dead_clearance() {
        let header = "cf_clearance=old; __cf_bm=old; nexusmods_session=account; nexusmods_session_refresh=keep";
        let planted = cookies_to_plant(header).unwrap();
        let names: Vec<&str> = planted.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["nexusmods_session", "nexusmods_session_refresh"]);
        assert!(planted.iter().all(|(_, value)| value != "old"));
    }

    #[test]
    fn renewal_without_an_account_cookie_refuses() {
        let err = cookies_to_plant("cf_clearance=old").unwrap_err();
        assert!(account_signed_out(&Error::invalid(
            "the saved Nexus account is signed out; sign in again with `loom nexus login`"
        )));
        assert!(!account_signed_out(&err));
        assert!(!err.to_string().contains("old"));
    }

    #[test]
    fn the_sign_in_post_is_the_form_and_nothing_else() {
        assert!(is_sign_in_post("POST", "https://users.nexusmods.com/auth/sign_in"));
        assert!(is_sign_in_post("post", "https://USERS.NEXUSMODS.COM/auth/sign_in/?return=1"));
        assert!(is_sign_in_post("POST", "https://user:secret@users.nexusmods.com:443/auth/sign_in"));
        assert!(
            !is_sign_in_post("GET", "https://users.nexusmods.com/auth/sign_in"),
            "loading the page is not signing in"
        );
        assert!(!is_sign_in_post("POST", "https://users.nexusmods.com/auth/password/new"));
        assert!(!is_sign_in_post("POST", "https://users.nexusmods.com/auth/sign_in/extra"));
        assert!(!is_sign_in_post("POST", "https://api.nexusmods.com/auth/sign_in"));
        assert!(!is_sign_in_post("POST", "https://users.nexusmods.com.evil.com/auth/sign_in"));
        assert!(!is_sign_in_post("POST", "https://example.com/login"));
    }

    #[test]
    fn a_fresh_profile_is_marked_past_first_run() {
        let dir = tempfile::tempdir().unwrap();
        prepare_profile(dir.path()).unwrap();
        assert!(dir.path().join("First Run").is_file(), "the sentinel is what skips Chromium's first run");
        let state = std::fs::read_to_string(dir.path().join("Local State")).unwrap();
        assert!(state.contains("has_user_seen_fre"));
        let initial = std::fs::read_to_string(dir.path().join("initial_preferences")).unwrap();
        assert!(initial.contains("\"import_saved_passwords\": false"));
        assert!(initial.contains("\"import_cookies\": false"));
        assert!(initial.contains("\"skip_first_run_ui\": true"));
        let prefs = std::fs::read_to_string(dir.path().join("Default").join("Preferences")).unwrap();
        assert!(prefs.contains("\"password_manager_enabled\": false"));
        assert!(prefs.contains("\"credentials_enable_autosignin\": false"));
        assert!(prefs.contains("\"allowed\": false"), "the profile must not sign in to the browser");
    }

    #[test]
    fn a_header_round_trips_into_names() {
        let pairs = parse_header("a=1; b=2; c=with=equals");
        assert_eq!(pairs[2], ("c".into(), "with=equals".into()));
    }
}
