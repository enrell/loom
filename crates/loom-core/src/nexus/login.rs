//! Signing in to Nexus Mods from the command line.
//!
//! The desktop app captures the session from its own WebView2, which needs the
//! GUI. This is the same thing without it: launch a real browser on a throwaway
//! profile, let the user sign in, then read the cookies over the DevTools
//! protocol.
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
use serde_json::json;

use super::cdp::{Cdp, Cookie};
use crate::error::{Error, Result};

const SIGN_IN: &str = "https://users.nexusmods.com/auth/sign_in";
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
pub struct Login {
    pub names: Vec<String>,
    pub user_agent: String,
    /// Whether the browser held a Cloudflare clearance.
    pub has_clearance: bool,
    /// Whether the saved session still passes Cloudflare right now.
    pub live: bool,
    /// True when this ran in WSL and the Windows build did the work.
    pub delegated: bool,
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
}

impl Default for Options {
    fn default() -> Self {
        Self { timeout: Duration::from_secs(360), browser: None, keep_open: false }
    }
}

/// Signs in and returns the session. The caller saves it.
pub fn capture(opts: &Options) -> Result<Session> {
    // The browser has to be a Windows one, and its debugging port only listens
    // on the Windows loopback. Inside WSL, let the Windows build do the work.
    if crate::wsl::inside() {
        return from_wsl(opts);
    }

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
    std::fs::create_dir_all(&profile).map_err(|e| Error::Network(format!("could not make a browser profile: {e}")))?;

    let port = free_port()?;
    let mut browser = Browser::launch(&exe, &profile, port)?;
    let outcome = capture_with(&mut browser, port, opts);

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
fn from_wsl(opts: &Options) -> Result<Session> {
    let exe = windows_loom().ok_or_else(|| {
        Error::Invalid(
            "signing in needs a Windows browser, and its debugging port is not reachable from \
             WSL: install Loom on Windows first (run scripts/install.ps1 there, or \
             `just install-windows` from WSL) and try again"
                .into(),
        )
    })?;
    let mut cmd = Command::new(&exe);
    cmd.arg("nexus").arg("login").arg("--timeout").arg(opts.timeout.as_secs().to_string());
    if let Some(b) = &opts.browser {
        cmd.arg("--browser").arg(b);
    }
    if opts.keep_open {
        cmd.arg("--keep-open");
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
            "{} nexus login failed (exit {})",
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
fn windows_loom() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let exe = PathBuf::from(local).join("Programs").join("Loom").join("loom.exe");
    exe.is_file().then_some(exe)
}

// ---------------------------------------------------------------- the browser

/// A running browser, killed when this value drops.
struct Browser(Child);

impl Browser {
    fn launch(exe: &Path, profile: &Path, port: u16) -> Result<Self> {
        let child = Command::new(exe)
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg(format!("--remote-debugging-port={port}"))
            .args(["--no-first-run", "--no-default-browser-check"])
            .args(["--disable-features=msEdgeWelcomePage,msEdgeFirstRunExperience"])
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

    note("a browser window opened on a throwaway profile; your own browser is untouched");
    cdp.send("Page.navigate", json!({ "url": SIGN_IN }))?;
    note(&format!("sign in at {SIGN_IN} in that window (waiting up to {}s)", opts.timeout.as_secs()));
    wait_described(&mut cdp, opts.timeout, &mut signed_in, where_it_is, "you to sign in on nexusmods.com")?;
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

    let user_agent = cdp
        .eval("navigator.userAgent")
        .ok()
        .and_then(|v| v.get("value").and_then(|v| v.as_str()).map(str::to_owned))
        .filter(|ua| !ua.trim().is_empty())
        .unwrap_or_default();

    let cookies = usable(&cdp.cookies()?);
    if !cookies.iter().any(|c| c.name == "nexusmods_session") {
        return Err(Error::Network("the sign-in did not produce a session cookie".into()));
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
/// `nexusmods_session` alone proves nothing: the site hands one to anonymous
/// visitors too, so waiting for it alone sails straight past a login that never
/// happened. Signing in also takes the user off `/auth/`, so the two together
/// mean an account is really attached to this profile.
fn signed_in(cdp: &mut Cdp) -> Result<bool> {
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
    Ok(on_nexus && !path.contains("sign_in") && !path.contains("register"))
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
        })
        .unwrap();
        assert!(report.contains("cf_clearance"));
        assert!(!report.contains("secret-value"), "cookie values must never be reported");
    }

    #[test]
    fn a_header_round_trips_into_names() {
        let pairs = parse_header("a=1; b=2; c=with=equals");
        assert_eq!(pairs[2], ("c".into(), "with=equals".into()));
    }
}
