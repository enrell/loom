//! Nexus Mods: search, file listings and downloads.
//!
//! Downloads pick a route automatically:
//!
//! * **API key** (`config.nexus_api_key`): the public v1 API. Premium accounts
//!   get a cdn URL directly; free accounts are refused (HTTP 403) and fall
//!   through to the session route when one is configured.
//! * **Session** (`config.nexus_cookies` + `nexus_user_agent`, no key): the
//!   website's own pipeline — GraphQL for metadata, the Cloudflare-gated
//!   `www` hop for a signed `nxm://` link (Chrome TLS emulation plus the
//!   saved cookies), then v1 `download_link` with the session cookie. Works
//!   for free and premium accounts; captured in Settings → Nexus Mods.
//! * `nxm://` links (`handle_nxm`) use the key/expires pair the link carries,
//!   with whichever credential is configured.
//!
//! See the nexusmods-frontend-api wiki, "06 — Fluxo de download".

mod cdp;
mod gql;
pub mod login;
mod www;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Context, Error, Result};
use crate::fsx;
use crate::library::{Game, Loom};
use crate::mods::{InstallOptions, ModMeta, NexusRef};
use crate::runtime::{Fit, RuntimeInfo, Verdict, fit};

pub use gql::{DlcRequirement, ModDetails, ModFile, ModRequirement, ModSummary};

const API: &str = "https://api.nexusmods.com/v1";
const API_UA: &str = concat!("Loom/", env!("CARGO_PKG_VERSION"));
const USER_AGENT: &str = concat!("Loom/", env!("CARGO_PKG_VERSION"), " (+https://github.com/enrell/loom)");

/// A parsed `nxm://` link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NxmLink {
    pub domain: String,
    pub mod_id: u64,
    pub file_id: u64,
    pub key: Option<String>,
    pub expires: Option<u64>,
}

/// A parsed `https://www.nexusmods.com/<domain>/mods/<mod_id>` link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NexusModUrl {
    pub domain: String,
    pub mod_id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_id: Option<u64>,
}

impl NexusModUrl {
    pub fn parse(url: &str) -> Result<Self> {
        let bad = || Error::invalid(format!("{url:?} is not a nexusmods.com/<game>/mods/<id> link"));
        let u = url.trim();
        let rest = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")).unwrap_or(u);
        let rest = rest.split_once('#').map_or(rest, |(a, _)| a);
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let mut parts = path.trim_matches('/').split('/');
        let host = parts.next().ok_or_else(bad)?;
        if !host.eq_ignore_ascii_case("nexusmods.com") && !host.eq_ignore_ascii_case("www.nexusmods.com") {
            return Err(bad());
        }
        let domain = parts.next().ok_or_else(bad)?.to_ascii_lowercase();
        if !parts.next().is_some_and(|p| p.eq_ignore_ascii_case("mods")) {
            return Err(bad());
        }
        let mod_id: u64 = parts.next().ok_or_else(bad)?.parse().map_err(|_| bad())?;
        let mut file_id = match (parts.next(), parts.next()) {
            (Some(k), Some(fid)) if k.eq_ignore_ascii_case("files") => fid.parse().ok(),
            _ => None,
        };
        for kv in query.split('&') {
            if let Some(("file_id" | "id", v)) = kv.split_once('=')
                && let Ok(fid) = v.parse::<u64>()
            {
                file_id = Some(fid);
            }
        }
        Ok(Self { domain, mod_id, file_id })
    }
}

impl NxmLink {
    pub fn parse(url: &str) -> Result<Self> {
        let bad = || Error::invalid(format!("{url:?} is not an nxm://<game>/mods/<id>/files/<id> link"));
        let rest = url.trim().get(6..).filter(|_| url.trim()[..6].eq_ignore_ascii_case("nxm://")).ok_or_else(bad)?;
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
        let [domain, "mods", m, "files", f] = parts.as_slice() else {
            return Err(bad());
        };
        let mut link = NxmLink {
            domain: domain.to_ascii_lowercase(),
            mod_id: m.parse().map_err(|_| bad())?,
            file_id: f.parse().map_err(|_| bad())?,
            key: None,
            expires: None,
        };
        for kv in query.split('&') {
            match kv.split_once('=') {
                Some(("key", v)) => link.key = Some(v.to_owned()),
                Some(("expires", v)) => link.expires = v.parse().ok(),
                _ => {}
            }
        }
        Ok(link)
    }
}

/// What the Nexus side knows about the download.
#[derive(Debug, Clone, Serialize)]
pub struct Downloaded {
    pub game: String,
    pub archive: PathBuf,
    /// The file the site delivered, when its listing could be fetched.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<ModFile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mod_info: Option<ModSummary>,
    /// How the download URL was obtained: `api-key`, `session` or `direct`.
    pub via: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<crate::mods::Installed>,
    /// How the downloaded file fits the game's version and store, when its
    /// listing says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<Fit>,
    /// The archive was already in the downloads folder.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cached: bool,
}

/// How a download is handled.
#[derive(Debug, Clone)]
pub struct DownloadOptions {
    /// Install after downloading (otherwise only download).
    pub install: bool,
    /// Answers for the archive's FOMOD installer (see `loom_fomod_options`).
    pub choices: Vec<String>,
    /// Ignore a FOMOD installer and lay the archive out by its folders.
    pub no_fomod: bool,
    /// The name the caller expects the mod to have. A mod whose page title
    /// doesn't contain it is refused before anything is downloaded, which
    /// catches a wrong mod id.
    pub expect: Option<String>,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self { install: true, choices: Vec::new(), no_fomod: false, expect: None }
    }
}

impl DownloadOptions {
    pub fn new(install: bool) -> Self {
        Self { install, ..Self::default() }
    }
}

/// One file in a compact listing.
#[derive(Debug, Clone, Serialize)]
pub struct FileEntry {
    pub file_id: u64,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub category: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Plain text, shortened.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// How the file fits this game's version and store, when it says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<Fit>,
}

/// A mod's files for deciding what to download: current files only (unless
/// asked for all), plain-text descriptions, and how each fits the game.
#[derive(Debug, Clone, Serialize)]
pub struct FileListing {
    pub game: String,
    pub mod_info: ModSummary,
    /// The game's version and store the fit was computed for.
    pub runtime: RuntimeInfo,
    /// The file `loom_nexus_download` takes without a `file_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommended: Option<u64>,
    pub files: Vec<FileEntry>,
    /// Archived, removed and old files left out.
    pub hidden: usize,
}

/// One mod to install in a batch.
#[derive(Debug, Clone, Default)]
pub struct InstallRequest {
    pub mod_id: u64,
    pub file_id: Option<u64>,
    pub expect: Option<String>,
    pub choices: Vec<String>,
}

/// What happened to one mod of a batch.
#[derive(Debug, Clone, Serialize)]
pub struct BatchItem {
    pub mod_id: u64,
    /// `installed`, `failed` or `skipped` (an earlier failure made the rest pointless).
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<crate::mods::Installed>,
    /// The file that was downloaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<FileEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// An archive in the downloads folder.
#[derive(Debug, Clone, Serialize)]
pub struct DownloadEntry {
    pub file: String,
    pub bytes: u64,
    /// Mods installed from it.
    pub used_by: Vec<String>,
}

/// Tags removed, entities decoded, whitespace folded, cut at `max` characters.
fn plain(html: &str, max: usize) -> String {
    let mut out = String::with_capacity(html.len().min(max * 2));
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' if in_tag => in_tag = false,
            _ if in_tag => {}
            _ => out.push(c),
        }
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        let mut cut: String = flat.chars().take(max).collect();
        cut.push('…');
        cut
    }
}

fn alnum(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Whether a mod called `actual` is the one the caller meant by `expected`:
/// one name contains the other, or every word of `expected` is in `actual`.
pub fn name_matches(expected: &str, actual: &str) -> bool {
    let (e, a) = (alnum(expected), alnum(actual));
    if e.is_empty() {
        return true;
    }
    if a.contains(&e) || e.contains(&a) {
        return true;
    }
    let words: Vec<String> =
        expected.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 2).map(alnum).collect();
    !words.is_empty() && words.iter().all(|w| a.contains(w))
}

fn check_expected(expect: Option<&str>, mod_id: u64, actual: Option<&ModSummary>) -> Result<()> {
    let (Some(expect), Some(actual)) = (expect, actual) else { return Ok(()) };
    if name_matches(expect, &actual.name) {
        Ok(())
    } else {
        Err(Error::invalid(format!(
            "mod {mod_id} is {:?}, not {expect:?}: wrong id? Nothing was downloaded; search for the mod by name (loom_nexus_search)",
            actual.name
        )))
    }
}

fn is_current(f: &ModFile) -> bool {
    !matches!(f.category.as_str(), "OLD_VERSION" | "ARCHIVED" | "REMOVED")
}

fn file_fit(f: &ModFile, rt: &RuntimeInfo) -> Fit {
    fit(&format!("{} {} {}", f.name, plain(f.description.as_deref().unwrap_or(""), 600), f.file_name), rt)
}

/// The file to download: `file_id`; else the current main file that fits the
/// game's version and store (script extender mods ship one build per game
/// version); else the newest main file, else the newest current file.
fn select_file<'a>(files: &'a [ModFile], file_id: Option<u64>, rt: &RuntimeInfo) -> Result<&'a ModFile> {
    if let Some(id) = file_id {
        return files
            .iter()
            .find(|f| f.file_id == id)
            .ok_or_else(|| Error::invalid(format!("the mod has no file {id}; list its files first")));
    }
    let newest = |keep: &dyn Fn(&ModFile) -> bool| files.iter().filter(|f| keep(f)).max_by_key(|f| f.uploaded);
    let best_fit = |pool: Vec<&'a ModFile>| {
        pool.into_iter()
            .map(|f| (file_fit(f, rt), f))
            .filter(|(fit, _)| fit.verdict == Verdict::Match)
            .max_by_key(|(fit, f)| (fit.score, f.uploaded))
            .map(|(_, f)| f)
    };
    let main: Vec<&ModFile> = files.iter().filter(|f| matches!(f.category.as_str(), "MAIN" | "UPDATE")).collect();
    let fits_game = best_fit(main.clone()).or_else(|| {
        // Every main file is for another version: look in the optional ones.
        let all_wrong = !main.is_empty() && main.iter().all(|f| file_fit(f, rt).verdict == Verdict::Mismatch);
        all_wrong.then(|| best_fit(files.iter().filter(|f| f.category == "OPTIONAL").collect())).flatten()
    });
    let chosen = fits_game
        .or_else(|| newest(&|f| f.category == "MAIN"))
        .or_else(|| newest(&|f| is_current(f)))
        .or_else(|| newest(&|_| true))
        .ok_or_else(|| Error::invalid("the mod has no files to download"))?;
    // The newest file is a build for another version: installing it is how a
    // game ends up failing to start. Say so; `file_id` overrides.
    let verdict = file_fit(chosen, rt);
    if verdict.verdict == Verdict::Mismatch {
        return Err(Error::invalid(format!(
            "no file of this mod fits the game ({}): {:?} is {}. Nothing was downloaded; \
             loom_nexus_files lists the others, and file_id installs one anyway",
            rt.describe(),
            chosen.name,
            verdict.reason
        )));
    }
    Ok(chosen)
}

/// A readable archive name: `<mod>-<mod id>-<file id>`.
fn archive_base(mod_name: &str, mod_id: u64, file_id: u64) -> String {
    let name: String =
        mod_name.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).take(60).collect();
    let name = name.trim().trim_end_matches('.').to_owned();
    format!("{}-{mod_id}-{file_id}", if name.is_empty() { "mod".to_owned() } else { name })
}

/// Whether Nexus downloads are ready, and as whom.
#[derive(Debug, Clone, Serialize)]
pub struct NexusStatus {
    /// The route downloads will take: `api-key`, `session` or `none`.
    pub mode: String,
    pub api_key: bool,
    pub session: bool,
    /// The signed-in account (checked live when an API key is set).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<NexusUser>,
    /// What is missing or rejected, if anything.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct NexusUser {
    pub name: String,
    #[serde(default)]
    pub is_premium: bool,
    #[serde(default)]
    pub is_supporter: bool,
}

/// Search results (best-endorsed first).
#[derive(Debug, Clone, Serialize)]
pub struct SearchResults {
    /// Matches in the whole game, not just this page.
    pub total: u64,
    pub mods: Vec<ModSummary>,
}

/// One mod plus its file list.
#[derive(Debug, Clone, Serialize)]
pub struct ModFiles {
    pub game: String,
    pub domain: String,
    pub mod_info: ModSummary,
    pub files: Vec<ModFile>,
}

/// Full structured info of a mod: README (`description`), requirements, tags and files.
#[derive(Debug, Clone, Serialize)]
pub struct ModPage {
    pub game: String,
    pub domain: String,
    pub mod_info: ModDetails,
    pub files: Vec<ModFile>,
}

#[derive(Debug, Clone, Deserialize)]
struct DownloadLink {
    #[serde(rename = "URI")]
    uri: String,
}

fn api_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .build();
        ureq::Agent::new_with_config(config)
    })
}

fn download_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(None)
            .timeout_connect(Some(Duration::from_secs(30)))
            .build();
        ureq::Agent::new_with_config(config)
    })
}

/// `GET api.nexusmods.com/v1…` returning the status instead of failing on 4xx
/// (the download routes branch on 401/403).
fn api_get(path: &str, key: Option<&str>, cookies: Option<&str>) -> Result<(u16, Vec<u8>)> {
    let mut req = api_agent()
        .get(format!("{API}{path}"))
        .header("Application-Name", "Loom")
        .header("Application-Version", env!("CARGO_PKG_VERSION"))
        .header("user-agent", API_UA);
    if let Some(key) = key {
        req = req.header("apikey", key);
    }
    if let Some(cookies) = cookies {
        req = req.header("cookie", cookies);
    }
    let mut resp = req.call().map_err(|e| Error::Network(format!("Nexus API: {e}")))?;
    let status = resp.status().as_u16();
    let mut body = Vec::new();
    resp.body_mut().as_reader().read_to_end(&mut body).map_err(|e| Error::Network(format!("Nexus API: {e}")))?;
    Ok((status, body))
}

/// v1 `download_link`: the CDN URL for one file. `nxm` carries the site's
/// key/expires pair; `cookies` the session that minted it.
fn download_link(
    domain: &str,
    mod_id: u64,
    file_id: u64,
    key: Option<&str>,
    cookies: Option<&str>,
    nxm: Option<(&str, u64)>,
) -> Result<String> {
    let mut path = format!("/games/{domain}/mods/{mod_id}/files/{file_id}/download_link.json");
    if let Some((k, expires)) = nxm {
        use std::fmt::Write as _;
        let _ = write!(path, "?key={k}&expires={expires}");
    }
    let (status, body) = api_get(&path, key, cookies)?;
    match status {
        200 => {
            let links: Vec<DownloadLink> = serde_json::from_slice(&body)
                .map_err(|e| Error::Network(format!("Nexus API: unreadable download link: {e}")))?;
            links
                .into_iter()
                .map(|l| l.uri)
                .find(|u| !u.trim().is_empty())
                .ok_or_else(|| Error::Network("Nexus returned no download location".into()))
        }
        401 | 403 => {
            let hint = if key.is_some() && nxm.is_none() {
                "an API key only downloads directly for Premium accounts — free accounts use a \
                 captured browser session (Settings → Nexus Mods), or upgrade to Premium"
            } else {
                "the signed link may have expired — try the download again"
            };
            Err(Error::Network(format!("Nexus API refused the download link (HTTP {status}): {hint}")))
        }
        _ => Err(Error::Network(format!("Nexus API: HTTP {status} while resolving the download"))),
    }
}

/// Whether a saved session carries Cloudflare's clearance. Without it the
/// `www` hop is refused no matter how valid the rest of the cookies are.
fn has_clearance(session: &www::Session) -> bool {
    session
        .cookies
        .split(';')
        .any(|piece| piece.trim_start().strip_prefix("cf_clearance=").is_some_and(|v| !v.is_empty()))
}

impl Loom {
    /// The API key from the config or `NEXUS_API_KEY`.
    fn nexus_key(&self) -> Option<String> {
        self.config
            .nexus_api_key
            .clone()
            .or_else(|| std::env::var("NEXUS_API_KEY").ok())
            .map(|k| k.trim().to_owned())
            .filter(|k| !k.is_empty())
    }

    /// The captured browser session, if both halves are present.
    fn nexus_session(&self) -> Option<www::Session> {
        let cookies = self.config.nexus_cookies.as_deref().map(str::trim).filter(|c| !c.is_empty())?;
        let user_agent = self.config.nexus_user_agent.as_deref().map(str::trim).filter(|u| !u.is_empty())?;
        Some(www::Session { cookies: cookies.to_owned(), user_agent: user_agent.to_owned() })
    }

    /// True when the captured browser session would still pass Cloudflare
    /// right now (false with no session at all). Available to the desktop app,
    /// which keeps the session warm in the background.
    pub fn nexus_probe(&self) -> bool {
        self.nexus_session().is_some_and(|session| www::probe(&session))
    }

    /// Signs in to Nexus Mods from a real browser and saves the session, so
    /// downloads work without the desktop app. Inside WSL this runs the Windows
    /// build, which writes this same library.
    pub fn nexus_login(&mut self, opts: &login::Options) -> Result<login::Login> {
        let delegated = crate::wsl::inside();
        let session = login::capture(opts)?;
        self.config.nexus_cookies = Some(session.header);
        self.config.nexus_user_agent = Some(session.user_agent.clone());
        self.save_config()?;
        let live = self.nexus_probe();
        Ok(login::Login {
            names: session.names,
            user_agent: session.user_agent,
            has_clearance: session.has_clearance,
            live,
            delegated,
        })
    }

    /// Checks what Nexus Mods downloads will use (validating a saved key live).
    pub fn nexus_status(&self) -> Result<NexusStatus> {
        let api_key = self.nexus_key();
        let session = self.nexus_session();
        let incomplete_session = self.config.nexus_cookies.is_some() && self.config.nexus_user_agent.is_none();
        let mode = if api_key.is_some() {
            "api-key"
        } else if session.is_some() {
            "session"
        } else {
            "none"
        };
        let mut status = NexusStatus {
            mode: mode.into(),
            api_key: api_key.is_some(),
            session: session.is_some(),
            user: None,
            problem: None,
        };
        if let Some(key) = &api_key {
            match api_get("/users/validate.json", Some(key), None) {
                Ok((200, body)) => {
                    if let Ok(user) = serde_json::from_slice::<NexusUser>(&body) {
                        status.user = Some(user);
                    }
                }
                Ok((code, _)) => status.problem = Some(format!("the Nexus API key was rejected (HTTP {code})")),
                Err(e) => status.problem = Some(e.to_string()),
            }
        } else if incomplete_session {
            status.problem = Some(
                "saved Nexus cookies have no user agent — sign in again with `loom nexus login` \
                 (or capture the session again in Settings → Nexus Mods)"
                    .to_owned(),
            );
        } else if session.as_ref().is_some_and(|s| !has_clearance(s)) {
            // Cookies and a user agent are not enough on their own: Cloudflare
            // refuses the `www` hop without the clearance it issues on a real
            // page load. This used to look like a working session.
            status.problem = Some(
                "the saved Nexus session has no Cloudflare clearance, so every download to \
                 www.nexusmods.com is refused — sign in again with `loom nexus login`"
                    .to_owned(),
            );
        } else if session.is_none() {
            status.problem = Some(
                "downloads are not set up: save a Nexus API key (Premium) or capture a browser session (free) in Settings → Nexus Mods"
                    .to_owned(),
            );
        }
        Ok(status)
    }

    /// Searches Nexus Mods for mods of a set-up game, best-endorsed first.
    pub fn nexus_search(&self, game: &str, query: &str, count: usize) -> Result<SearchResults> {
        let game = self.game(game)?;
        let domain = nexus_domain(&game)?;
        let (total, mods) = gql::search(&domain, query, count.clamp(1, 50))?;
        Ok(SearchResults { total, mods })
    }

    /// A Nexus mod's info and files.
    pub fn nexus_files(&self, game: &str, mod_id: u64) -> Result<ModFiles> {
        let game = self.game(game)?;
        let domain = nexus_domain(&game)?;
        let gid = gql::game_id(&domain)?;
        let mod_info = gql::mod_info(&domain, gid, mod_id)?;
        let files = gql::files(&domain, gid, mod_id)?;
        Ok(ModFiles { game: game.id().to_owned(), domain, mod_info, files })
    }

    /// Full structured details of a Nexus mod (README/description, requirements,
    /// tags and files) by `(game, mod_id)`.
    pub fn nexus_mod(&self, game: &str, mod_id: u64) -> Result<ModPage> {
        let game = self.game(game)?;
        let domain = nexus_domain(&game)?;
        let gid = gql::game_id(&domain)?;
        let mod_info = gql::mod_details(&domain, gid, mod_id)?;
        let files = gql::files(&domain, gid, mod_id)?;
        Ok(ModPage { game: game.id().to_owned(), domain, mod_info, files })
    }

    /// Full structured details of a Nexus mod from its page URL
    /// (`https://www.nexusmods.com/<domain>/mods/<id>`).
    pub fn nexus_mod_by_url(&self, url: &str) -> Result<ModPage> {
        let parsed = NexusModUrl::parse(url)?;
        let game_id =
            self.game_for_domain(&parsed.domain).map_or_else(|_| parsed.domain.clone(), |g| g.id().to_owned());
        let gid = gql::game_id(&parsed.domain)?;
        let mod_info = gql::mod_details(&parsed.domain, gid, parsed.mod_id)?;
        let files = gql::files(&parsed.domain, gid, parsed.mod_id)?;
        Ok(ModPage { game: game_id, domain: parsed.domain, mod_info, files })
    }

    /// A mod's files for choosing what to download: current files with
    /// plain-text descriptions, each rated against the game's version and
    /// store, and the one a download would take. `all` includes archived,
    /// removed and old files.
    pub fn nexus_file_list(&self, game: &str, mod_id: u64, all: bool) -> Result<FileListing> {
        let game = self.game(game)?;
        let domain = nexus_domain(&game)?;
        let gid = gql::game_id(&domain)?;
        let mod_info = gql::mod_info(&domain, gid, mod_id)?;
        let files = gql::files(&domain, gid, mod_id)?;
        let runtime = game.runtime();
        let recommended = select_file(&files, None, &runtime).ok().map(|f| f.file_id);
        let hidden = if all { 0 } else { files.iter().filter(|f| !is_current(f)).count() };
        let entries = files.iter().filter(|f| all || is_current(f)).map(|f| entry_of(f, &runtime)).collect();
        Ok(FileListing { game: game.id().to_owned(), mod_info, runtime, recommended, files: entries, hidden })
    }

    /// Downloads (and by default installs) a mod from Nexus Mods, with
    /// `file_id` or the file that fits the game (else the newest main file).
    pub fn nexus_download(
        &self,
        game_id: &str,
        mod_id: u64,
        file_id: Option<u64>,
        install: bool,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Downloaded> {
        self.nexus_download_with(game_id, mod_id, file_id, &DownloadOptions::new(install), progress)
    }

    /// [`Loom::nexus_download`] with FOMOD answers and a name check.
    pub fn nexus_download_with(
        &self,
        game_id: &str,
        mod_id: u64,
        file_id: Option<u64>,
        opts: &DownloadOptions,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Downloaded> {
        let game = self.game(game_id)?;
        let domain = nexus_domain(&game)?;
        let gid = gql::game_id(&domain)?;
        let mod_info = gql::mod_info(&domain, gid, mod_id)?;
        check_expected(opts.expect.as_deref(), mod_id, Some(&mod_info))?;
        let files = gql::files(&domain, gid, mod_id)?;
        let file = select_file(&files, file_id, &game.runtime())?;
        self.fetch(&game, &domain, mod_id, Some(&mod_info), file, opts, progress)
    }

    /// Downloads (and by default installs) a mod from a Nexus Mods URL
    /// (`https://www.nexusmods.com/<domain>/mods/<id>` or `nxm://...`),
    /// resolving the `nxm://` link automatically when given a page URL.
    pub fn nexus_download_url(
        &self,
        url: &str,
        file_id: Option<u64>,
        install: bool,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Downloaded> {
        self.nexus_download_url_with(url, file_id, &DownloadOptions::new(install), progress)
    }

    /// [`Loom::nexus_download_url`] with FOMOD answers and a name check.
    pub fn nexus_download_url_with(
        &self,
        url: &str,
        file_id: Option<u64>,
        opts: &DownloadOptions,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Downloaded> {
        if url.trim().get(..6).is_some_and(|p| p.eq_ignore_ascii_case("nxm://")) {
            return self.handle_nxm_with(url, opts, progress);
        }
        let parsed = NexusModUrl::parse(url)?;
        let game = self.game_for_domain(&parsed.domain)?;
        let gid = gql::game_id(&parsed.domain)?;
        let mod_info = gql::mod_info(&parsed.domain, gid, parsed.mod_id)?;
        check_expected(opts.expect.as_deref(), parsed.mod_id, Some(&mod_info))?;
        let files = gql::files(&parsed.domain, gid, parsed.mod_id)?;
        let file = select_file(&files, file_id.or(parsed.file_id), &game.runtime())?;
        self.fetch(&game, &parsed.domain, parsed.mod_id, Some(&mod_info), file, opts, progress)
    }

    /// Downloads an `nxm://` link and installs it (unless `install` is false).
    /// Works with an API key or with a captured session (the link's key is
    /// exchanged through v1 with whichever credential is configured).
    pub fn handle_nxm(
        &self,
        url: &str,
        install: bool,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Downloaded> {
        self.handle_nxm_with(url, &DownloadOptions::new(install), progress)
    }

    /// [`Loom::handle_nxm`] with FOMOD answers and a name check.
    pub fn handle_nxm_with(
        &self,
        url: &str,
        opts: &DownloadOptions,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Downloaded> {
        let link = NxmLink::parse(url)?;
        let game = self.game_for_domain(&link.domain)?;
        // Site metadata is nice-to-have here: the link alone is enough.
        let mut mod_info = None;
        let mut site_file = None;
        if let Ok(gid) = gql::game_id(&link.domain) {
            mod_info = gql::mod_info(&link.domain, gid, link.mod_id).ok();
            site_file = gql::files(&link.domain, gid, link.mod_id)
                .ok()
                .and_then(|files| files.into_iter().find(|f| f.file_id == link.file_id));
        }
        check_expected(opts.expect.as_deref(), link.mod_id, mod_info.as_ref())?;
        let file = site_file.unwrap_or_else(|| ModFile {
            file_id: link.file_id,
            uid: String::new(),
            name: format!("mod {}", link.mod_id),
            version: None,
            category: String::new(),
            file_name: format!("{}-{}-{}.archive", link.domain, link.mod_id, link.file_id),
            size: None,
            uploaded: 0,
            downloads: 0,
            primary: false,
            description: None,
        });
        let key = self.nexus_key();
        let session = self.nexus_session();
        if key.is_none() && session.is_none() {
            return Err(Error::invalid(
                "the nxm:// link needs a Nexus credential: set an API key (Premium) or capture a \
                 browser session (free) in Settings → Nexus Mods",
            ));
        }
        let uri = download_link(
            &link.domain,
            link.mod_id,
            link.file_id,
            key.as_deref(),
            session.as_ref().map(|s| s.cookies.as_str()),
            link.key.as_deref().zip(link.expires),
        )?;
        save_download(&game, &link.domain, link.mod_id, mod_info.as_ref(), &file, &uri, "nxm".into(), opts, progress)
    }

    /// Resolves the download URL (unless the archive is already in the
    /// downloads folder) and saves and installs it.
    #[allow(clippy::too_many_arguments)]
    fn fetch(
        &self,
        game: &Game,
        domain: &str,
        mod_id: u64,
        mod_info: Option<&ModSummary>,
        file: &ModFile,
        opts: &DownloadOptions,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Downloaded> {
        // A cached archive needs no credentials and no network.
        let (uri, via) = if cached_archive(game, mod_info, mod_id, file).is_some() {
            (String::new(), "cache".to_owned())
        } else {
            check_disk(game, file)?;
            self.resolve_uri(domain, mod_id, file)?
        };
        save_download(game, domain, mod_id, mod_info, file, &uri, via, opts, progress)
    }

    /// Installs several Nexus mods in a row. Each item is checked against its
    /// expected name before downloading; a failure doesn't stop the others,
    /// except one that would fail them all (no credentials, a Cloudflare
    /// block, a full disk): those stop the batch and the rest are `skipped`.
    pub fn nexus_install_many(
        &self,
        game_id: &str,
        requests: &[InstallRequest],
        progress: &mut dyn FnMut(u64, u64, Option<u64>),
    ) -> Result<Vec<BatchItem>> {
        self.game(game_id)?;
        let mut out = Vec::with_capacity(requests.len());
        let mut stopped: Option<String> = None;
        for r in requests {
            if let Some(why) = &stopped {
                out.push(BatchItem {
                    mod_id: r.mod_id,
                    status: "skipped",
                    installed: None,
                    file: None,
                    error: Some(format!("not tried: {why}")),
                });
                continue;
            }
            let opts = DownloadOptions {
                install: true,
                choices: r.choices.clone(),
                no_fomod: false,
                expect: r.expect.clone(),
            };
            let id = r.mod_id;
            match self.nexus_download_with(game_id, id, r.file_id, &opts, &mut |d, t| progress(id, d, t)) {
                Ok(d) => {
                    let runtime = self.game(game_id)?.runtime();
                    out.push(BatchItem {
                        mod_id: id,
                        status: "installed",
                        installed: d.installed,
                        file: d.file.as_ref().map(|f| entry_of(f, &runtime)),
                        error: None,
                    });
                }
                Err(e) => {
                    let msg = e.to_string();
                    let fatal = msg.contains("Cloudflare")
                        || msg.contains("downloads are not set up")
                        || msg.contains("needs a Nexus credential")
                        || msg.contains("not enough disk space")
                        || msg.contains("refused the download link");
                    if fatal {
                        stopped = Some(msg.clone());
                    }
                    out.push(BatchItem { mod_id: id, status: "failed", installed: None, file: None, error: Some(msg) });
                }
            }
        }
        Ok(out)
    }

    /// Installs a mod again from the archive it came from (downloading it
    /// again from Nexus when the archive is gone), keeping its place in the
    /// profiles. This is how a FOMOD is answered differently.
    pub fn reinstall_mod(
        &self,
        game_id: &str,
        name: &str,
        choices: &[String],
        no_fomod: bool,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<crate::mods::Installed> {
        let game = self.game(game_id)?;
        let meta = game.mod_meta(name)?;
        let mut opts = InstallOptions {
            name: Some(name.to_owned()),
            replace: true,
            meta: meta.clone(),
            choices: choices.to_vec(),
            no_fomod,
        };
        if let Some(src) = meta.source.as_deref().map(PathBuf::from).filter(|p| p.exists()) {
            return game.install_mod(&src, &opts);
        }
        let Some(nx) = &meta.nexus else {
            return Err(Error::invalid(format!(
                "{name:?} was installed from {}, which is gone, and it has no Nexus origin to download again",
                meta.source.as_deref().unwrap_or("an unknown source")
            )));
        };
        let file_id = nx.file_id.ok_or_else(|| {
            Error::invalid(format!("{name:?} has no recorded Nexus file; download it again with loom_nexus_download"))
        })?;
        let dl = DownloadOptions { install: false, ..DownloadOptions::default() };
        let d = self.nexus_download_with(game_id, nx.mod_id, Some(file_id), &dl, progress)?;
        opts.meta.source = Some(d.archive.display().to_string());
        game.install_mod(&d.archive, &opts)
    }

    /// Resolves where to download `file` from, trying the API key first
    /// (Premium) and the captured session otherwise (free).
    fn resolve_uri(&self, domain: &str, mod_id: u64, file: &ModFile) -> Result<(String, String)> {
        let key = self.nexus_key();
        let session = self.nexus_session();
        if let Some(key) = &key {
            match download_link(domain, mod_id, file.file_id, Some(key), None, None) {
                Ok(uri) => return Ok((uri, "api-key".into())),
                Err(api_error) if session.is_none() => return Err(api_error),
                Err(_) => {} // free account: fall through to the session route
            }
        }
        if let Some(session) = &session {
            if file.uid.is_empty() {
                return Err(Error::invalid(format!(
                    "cannot resolve a download URL for file {} without a session uid",
                    file.file_id
                )));
            }
            let rendered = www::resolve(session, &file.uid, file.file_id)?;
            if rendered.starts_with("http://") || rendered.starts_with("https://") {
                return Ok((rendered, "direct".into()));
            }
            let link = NxmLink::parse(&rendered)?;
            let uri = download_link(
                domain,
                mod_id,
                file.file_id,
                key.as_deref(),
                Some(&session.cookies),
                link.key.as_deref().zip(link.expires),
            )?;
            return Ok((uri, "session".into()));
        }
        Err(Error::invalid(
            "downloads are not set up: save a Nexus API key (Premium) or capture a browser session \
             (free) in Settings → Nexus Mods",
        ))
    }

    /// The set-up game whose plugin declares this Nexus domain.
    pub fn game_for_domain(&self, domain: &str) -> Result<Game> {
        for id in self.game_ids()? {
            if let Ok(g) = self.game(&id)
                && g.spec().nexus_domain.as_deref() == Some(domain)
            {
                return Ok(g);
            }
        }
        Err(Error::invalid(format!("no set-up game uses the Nexus domain {domain:?}; add its plugin and game first")))
    }
}

fn entry_of(f: &ModFile, rt: &RuntimeInfo) -> FileEntry {
    let fit = file_fit(f, rt);
    FileEntry {
        file_id: f.file_id,
        name: f.name.clone(),
        version: f.version.clone(),
        category: f.category.clone(),
        size: f.size,
        description: plain(f.description.as_deref().unwrap_or(""), 220),
        fit: (fit.verdict != Verdict::Unknown).then_some(fit),
    }
}

const ARCHIVE_EXTS: [&str; 3] = ["zip", "7z", "rar"];

/// The archive of `file` if the downloads folder already has it (same size).
fn cached_archive(game: &Game, mod_info: Option<&ModSummary>, mod_id: u64, file: &ModFile) -> Option<PathBuf> {
    let base = archive_base(mod_info.map_or(file.name.as_str(), |m| m.name.as_str()), mod_id, file.file_id);
    std::fs::read_dir(game.downloads_dir()).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.file_stem().is_some_and(|s| s.to_string_lossy() == base)
            && p.extension().is_some_and(|e| ARCHIVE_EXTS.contains(&e.to_string_lossy().to_ascii_lowercase().as_str()))
            && file.size.is_none_or(|size| std::fs::metadata(p).is_ok_and(|m| m.len() == size))
    })
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1_073_741_824.0)
}

/// Refuses a download the drive can't hold (archive, extracted copy and the
/// mod being built need roughly four times the archive).
fn check_disk(game: &Game, file: &ModFile) -> Result<()> {
    let Some(size) = file.size else { return Ok(()) };
    let need = size.saturating_mul(4);
    if let Some(free) = fsx::free_space(&game.downloads_dir())
        && free < need
    {
        return Err(Error::invalid(format!(
            "not enough disk space: {:?} is {} and installing it needs about {} free, but only {} is free. \
             The downloads folder holds {}; loom_downloads_clean frees it (archives are downloaded again when needed)",
            file.name,
            gb(size),
            gb(need),
            gb(free),
            gb(fsx::dir_size(&game.downloads_dir()))
        )));
    }
    Ok(())
}

/// Streams `uri` into the game's `downloads/` (unless that archive is already
/// there) and installs it, setting Nexus metadata so `loom mods` and the
/// desktop app show the source.
#[allow(clippy::too_many_arguments)]
fn save_download(
    game: &Game,
    domain: &str,
    mod_id: u64,
    mod_info: Option<&ModSummary>,
    file: &ModFile,
    uri: &str,
    via: String,
    opts: &DownloadOptions,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Downloaded> {
    let (archive, cached) = if let Some(p) = cached_archive(game, mod_info, mod_id, file) {
        let len = std::fs::metadata(&p).map_or(0, |m| m.len());
        progress(len, Some(len));
        (p, true)
    } else {
        let base = archive_base(mod_info.map_or(file.name.as_str(), |m| m.name.as_str()), mod_id, file.file_id);
        let dir = game.downloads_dir();
        let tmp = dir.join(format!("{base}.download"));
        download(uri, &tmp, progress)?;
        // The CDN's names are opaque; the content says what it is.
        let ext = crate::archive::sniff_ext(&tmp)
            .or_else(|| {
                let e = Path::new(&file.file_name).extension()?.to_string_lossy().to_ascii_lowercase();
                ARCHIVE_EXTS.iter().find(|x| **x == e).copied()
            })
            .unwrap_or("bin");
        let dest = dir.join(format!("{base}.{ext}"));
        std::fs::rename(&tmp, &dest).ctx(|| format!("saving {}", dest.display()))?;
        (dest, false)
    };
    let installed = if opts.install {
        let install = InstallOptions {
            name: mod_info.map(|m| m.name.clone()).filter(|n| crate::paths::is_safe_name(n)),
            replace: true,
            meta: ModMeta {
                version: file.version.clone().or_else(|| mod_info.and_then(|m| m.version.clone())),
                nexus: Some(NexusRef { game: domain.to_owned(), mod_id, file_id: Some(file.file_id) }),
                ..ModMeta::default()
            },
            choices: opts.choices.clone(),
            no_fomod: opts.no_fomod,
        };
        Some(game.install_mod(&archive, &install)?)
    } else {
        None
    };
    let listed = !file.category.is_empty();
    Ok(Downloaded {
        game: game.id().to_owned(),
        archive,
        // The placeholder for a bare nxm link has no category; real listing
        // entries always have one.
        file: listed.then(|| file.clone()),
        mod_info: mod_info.cloned(),
        via,
        installed,
        fit: listed.then(|| file_fit(file, &game.runtime())).filter(|f| f.verdict != Verdict::Unknown),
        cached,
    })
}

/// What a clean of the downloads folder removed.
#[derive(Debug, Clone, Serialize)]
pub struct Cleaned {
    pub removed: usize,
    pub bytes: u64,
}

impl Game {
    /// Archives in the downloads folder, largest first, with the mods that
    /// were installed from each.
    pub fn downloads(&self) -> Result<Vec<DownloadEntry>> {
        let dir = self.downloads_dir();
        let mods = self.mods().unwrap_or_default();
        let mut out = Vec::new();
        if dir.is_dir() {
            for e in std::fs::read_dir(&dir).ctx(|| format!("reading {}", dir.display()))?.flatten() {
                let Ok(meta) = e.metadata() else { continue };
                if !meta.is_file() {
                    continue;
                }
                let path = e.path();
                let used_by = mods
                    .iter()
                    .filter(|m| m.meta.source.as_deref().is_some_and(|s| Path::new(s) == path))
                    .map(|m| m.name.clone())
                    .collect();
                out.push(DownloadEntry {
                    file: e.file_name().to_string_lossy().into_owned(),
                    bytes: meta.len(),
                    used_by,
                });
            }
        }
        out.sort_by_key(|d| std::cmp::Reverse(d.bytes));
        Ok(out)
    }

    /// Deletes every archive in the downloads folder. Installed mods are
    /// untouched; reinstalling one downloads its archive again.
    pub fn clean_downloads(&self) -> Result<Cleaned> {
        let mut cleaned = Cleaned { removed: 0, bytes: 0 };
        for d in self.downloads()? {
            let path = self.downloads_dir().join(&d.file);
            if std::fs::remove_file(&path).is_ok() {
                cleaned.removed += 1;
                cleaned.bytes += d.bytes;
            }
        }
        Ok(cleaned)
    }
}

/// The game's Nexus domain, or an explanation of why there is none.
fn nexus_domain(game: &Game) -> Result<String> {
    game.spec().nexus_domain.clone().ok_or_else(|| {
        Error::invalid(format!("{} does not use Nexus Mods (its plugin has no nexus_domain)", game.id()))
    })
}

/// Streams `url` to `dest` (via a `.part` file, resuming a partial one with
/// `Range`), reporting bytes done/total.
pub fn download(url: &str, dest: &Path, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<()> {
    let part = dest.with_extension("part");
    match download_once(url, dest, progress, true)? {
        Outcome::Done => Ok(()),
        Outcome::RangeRefused => {
            // The partial file is not useful (server replaced the file):
            // start over.
            std::fs::remove_file(&part).ok();
            download_once(url, dest, progress, false).map(|_| ())
        }
    }
}

enum Outcome {
    Done,
    RangeRefused,
}

fn download_once(url: &str, dest: &Path, progress: &mut dyn FnMut(u64, Option<u64>), resume: bool) -> Result<Outcome> {
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p).ctx(|| format!("creating {}", p.display()))?;
    }
    let part = dest.with_extension("part");
    let mut done = if resume { std::fs::metadata(&part).map_or(0, |m| m.len()) } else { 0 };
    let clean_url = sanitize_uri(url);
    let mut req = download_agent().get(&clean_url).header("user-agent", USER_AGENT);
    if done > 0 {
        req = req.header("range", format!("bytes={done}-"));
    }
    let mut resp = req.call().map_err(|e| Error::Network(format!("download: {e}")))?;
    let status = resp.status().as_u16();
    if status == 416 {
        return Ok(Outcome::RangeRefused); // ".part" is not what the server has
    }
    if !(200..300).contains(&status) {
        return Err(Error::Network(format!("download: HTTP {status} from {url}")));
    }
    let append = status == 206;
    if !append {
        done = 0;
    }
    let total = if append {
        resp.headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .and_then(content_range_total)
            .or_else(|| resp.body().content_length().map(|len| len + done))
    } else {
        resp.body().content_length()
    };
    let mut out = if append {
        std::fs::OpenOptions::new().append(true).create(true).open(&part)
    } else {
        std::fs::File::create(&part)
    }
    .ctx(|| format!("creating {}", part.display()))?;
    let mut reader = resp.body_mut().as_reader();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = reader.read(&mut buf).map_err(|e| Error::Network(format!("download: {e}")))?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).ctx(|| format!("writing {}", part.display()))?;
        done += n as u64;
        progress(done, total);
    }
    drop(out);
    if let Some(total) = total
        && done < total
    {
        return Err(Error::Network(format!(
            "download interrupted at {done} of {total} bytes — run it again to resume"
        )));
    }
    std::fs::rename(&part, dest).ctx(|| format!("saving {}", dest.display()))?;
    Ok(Outcome::Done)
}

/// `bytes 100-199/1000` → 1000.
fn content_range_total(value: &str) -> Option<u64> {
    value.rsplit_once('/')?.1.trim().parse().ok()
}

/// Percent-encodes raw spaces and non-ASCII bytes in CDN URLs (e.g.
/// `.../SkyUI SDK-12604-1-0.zip?md5=...`).
fn sanitize_uri(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for b in url.trim().bytes() {
        if b == b' ' || b <= 0x1f || b >= 0x7f {
            use std::fmt::Write as _;
            let _ = write!(out, "%{b:02X}");
        } else {
            out.push(b as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(file_id: u64, category: &str, uploaded: u64) -> ModFile {
        ModFile {
            file_id,
            uid: format!("u{file_id}"),
            name: "file".into(),
            version: None,
            category: category.into(),
            file_name: format!("f{file_id}.zip"),
            size: None,
            uploaded,
            downloads: 0,
            primary: false,
            description: None,
        }
    }

    #[test]
    fn parses_links() {
        let l = NxmLink::parse("nxm://SkyrimSpecialEdition/mods/266/files/123456?key=abc&expires=1700000000&user_id=1")
            .unwrap();
        assert_eq!(l.domain, "skyrimspecialedition");
        assert_eq!((l.mod_id, l.file_id), (266, 123_456));
        assert_eq!(l.key.as_deref(), Some("abc"));
        assert_eq!(l.expires, Some(1_700_000_000));
        assert!(NxmLink::parse("https://nexusmods.com").is_err());
        assert!(NxmLink::parse("nxm://x/mods/a/files/1").is_err());
    }

    #[test]
    fn picks_the_newest_main_file() {
        let files =
            vec![file(1, "MAIN", 100), file(2, "MAIN", 300), file(3, "OPTIONAL", 400), file(4, "ARCHIVED", 500)];
        assert_eq!(select_file(&files, None, &RuntimeInfo::default()).unwrap().file_id, 2);
        assert_eq!(select_file(&files, Some(4), &RuntimeInfo::default()).unwrap().file_id, 4);
        assert!(select_file(&files, Some(9), &RuntimeInfo::default()).is_err());
    }

    #[test]
    fn falls_back_when_no_main_file() {
        let files = vec![file(1, "ARCHIVED", 100), file(2, "OPTIONAL", 50), file(3, "OLD_VERSION", 200)];
        assert_eq!(select_file(&files, None, &RuntimeInfo::default()).unwrap().file_id, 2);
        let only_old = vec![file(1, "ARCHIVED", 100), file(2, "OLD_VERSION", 200)];
        assert_eq!(select_file(&only_old, None, &RuntimeInfo::default()).unwrap().file_id, 2);
    }

    fn named(file_id: u64, category: &str, uploaded: u64, name: &str, description: &str) -> ModFile {
        ModFile { name: name.into(), description: Some(description.into()), ..file(file_id, category, uploaded) }
    }

    fn gog_1179() -> RuntimeInfo {
        RuntimeInfo { version: Some(crate::runtime::Version::new(1, 6, 1179)), store: Some(crate::runtime::Store::Gog) }
    }

    #[test]
    fn prefers_the_file_built_for_the_games_version() {
        // Newest first would be the 1.7 build; the game is GOG 1.6.1179.
        let files = vec![
            named(1, "MAIN", 100, "Mod SE 1.5.97", "For Skyrim SE 1.5.97"),
            named(2, "MAIN", 200, "Mod GOG", "For the GOG version 1.6.1179"),
            named(3, "MAIN", 300, "Mod AE", "For Skyrim 1.7.100+"),
        ];
        assert_eq!(select_file(&files, None, &gog_1179()).unwrap().file_id, 2);
        // With no runtime information it is the newest main file, as before.
        assert_eq!(select_file(&files, None, &RuntimeInfo::default()).unwrap().file_id, 3);
        // An explicit file id always wins.
        assert_eq!(select_file(&files, Some(3), &gog_1179()).unwrap().file_id, 3);
    }

    #[test]
    fn an_optional_build_is_used_only_when_no_main_file_fits() {
        let main_fits_nothing = vec![
            named(1, "MAIN", 100, "Mod 1.7", "For 1.7.100+"),
            named(2, "OPTIONAL", 50, "Mod GOG", "GOG 1.6.1179 build"),
        ];
        assert_eq!(select_file(&main_fits_nothing, None, &gog_1179()).unwrap().file_id, 2);
        // A main file that doesn't mention a version is not "wrong": keep it.
        let generic_main = vec![
            named(1, "MAIN", 100, "Mod", "Everything in one archive"),
            named(2, "OPTIONAL", 50, "Mod GOG patch", "GOG 1.6.1179 patch"),
        ];
        assert_eq!(select_file(&generic_main, None, &gog_1179()).unwrap().file_id, 1);
    }

    #[test]
    fn a_mod_with_no_file_for_the_game_is_refused_not_guessed() {
        let only_new = vec![
            named(1, "MAIN", 300, "MCM Helper", "Skyrim 1.7.99+ and VR"),
            named(2, "MISCELLANEOUS", 100, "Backport", "For 1.5.97"),
        ];
        let err = select_file(&only_new, None, &gog_1179()).unwrap_err().to_string();
        assert!(
            err.contains("no file of this mod fits") && err.contains("1.6.1179") && err.contains("file_id"),
            "{err}"
        );
        // The user can still insist, and an unknown runtime never refuses.
        assert_eq!(select_file(&only_new, Some(1), &gog_1179()).unwrap().file_id, 1);
        assert_eq!(select_file(&only_new, None, &RuntimeInfo::default()).unwrap().file_id, 1);
        // A main file that doesn't say is not "wrong".
        let silent = vec![named(1, "MAIN", 300, "Some Mod", "Textures")];
        assert_eq!(select_file(&silent, None, &gog_1179()).unwrap().file_id, 1);
    }
    #[test]
    fn expected_names_catch_a_wrong_id() {
        assert!(name_matches("Triumvirate", "Triumvirate - Mind"));
        assert!(name_matches("Imperious", "Imperious - Races of Skyrim"));
        assert!(name_matches(
            "unofficial skyrim special edition patch",
            "Unofficial Skyrim Special Edition Patch - USSEP"
        ));
        assert!(name_matches("SkyUI", "SkyUI"));
        assert!(name_matches("Wet and Cold", "Wet and Cold SE"));
        assert!(!name_matches("Andromeda", "PhotetraX ENB"));
        assert!(!name_matches("Gemling Queen Jewelry", "Warmonger Armory"));
        let wrong = ModSummary {
            mod_id: 23211,
            name: "PhotetraX ENB".into(),
            version: None,
            author: None,
            summary: None,
            downloads: 0,
            endorsements: 0,
            adult: false,
            updated_at: None,
            category: None,
            thumbnail: None,
            picture: None,
            url: String::new(),
        };
        let err = check_expected(Some("Andromeda"), 23211, Some(&wrong)).unwrap_err().to_string();
        assert!(
            err.contains("PhotetraX ENB") && err.contains("Andromeda") && err.contains("Nothing was downloaded"),
            "{err}"
        );
        assert!(check_expected(None, 1, Some(&wrong)).is_ok());
        assert!(check_expected(Some("PhotetraX"), 1, Some(&wrong)).is_ok());
    }

    #[test]
    fn descriptions_become_short_plain_text() {
        assert_eq!(plain("<p>For <b>GOG</b> 1.6.1179&nbsp;only &amp; more</p>", 100), "For GOG 1.6.1179 only & more");
        assert_eq!(plain("abcdefghij", 4), "abcd…");
        assert_eq!(plain("", 4), "");
    }

    #[test]
    fn archives_get_readable_names() {
        assert_eq!(
            archive_base("Unofficial Skyrim Special Edition Patch - USSEP", 266, 733_846),
            "Unofficial Skyrim Special Edition Patch - USSEP-266-733846"
        );
        assert_eq!(archive_base("a/b:c", 1, 2), "a_b_c-1-2");
        assert_eq!(archive_base("", 1, 2), "mod-1-2");
        assert!(archive_base(&"x".repeat(200), 1, 2).len() < 80);
    }

    #[test]
    fn parses_content_range() {
        assert_eq!(content_range_total("bytes 100-199/1000"), Some(1000));
        assert_eq!(content_range_total("bytes */1000"), Some(1000));
        assert_eq!(content_range_total("bytes 0-1/*"), None);
    }

    #[test]
    fn parses_mod_urls() {
        let u = NexusModUrl::parse("https://www.nexusmods.com/skyrimspecialedition/mods/12604").unwrap();
        assert_eq!(u.domain, "skyrimspecialedition");
        assert_eq!(u.mod_id, 12604);
        assert_eq!(u.file_id, None);

        let u2 = NexusModUrl::parse(
            "https://nexusmods.com/SkyrimSpecialEdition/mods/12604?tab=files&file_id=749043#content",
        )
        .unwrap();
        assert_eq!(u2.domain, "skyrimspecialedition");
        assert_eq!(u2.mod_id, 12604);
        assert_eq!(u2.file_id, Some(749_043));

        let u3 = NexusModUrl::parse("www.nexusmods.com/skyrimspecialedition/mods/12604/files/749043").unwrap();
        assert_eq!(u3.file_id, Some(749_043));

        assert!(NexusModUrl::parse("https://example.com/skyrimspecialedition/mods/12604").is_err());
        assert!(NexusModUrl::parse("https://www.nexusmods.com/skyrimspecialedition").is_err());
    }

    #[test]
    fn sanitizes_cdn_uris() {
        assert_eq!(
            sanitize_uri("https://supporter-files.nexus-cdn.com/1704/12604/SkyUI SDK-12604-1-0.zip?md5=abc"),
            "https://supporter-files.nexus-cdn.com/1704/12604/SkyUI%20SDK-12604-1-0.zip?md5=abc"
        );
    }

    #[test]
    fn a_clearance_is_looked_for_by_name() {
        let with = www::Session { cookies: "nexusmods_session=abc; cf_clearance=xyz".into(), user_agent: "ua".into() };
        let without = www::Session { cookies: "nexusmods_session=abc; __cf_bm=xyz".into(), user_agent: "ua".into() };
        let empty = www::Session { cookies: "cf_clearance=".into(), user_agent: "ua".into() };
        assert!(has_clearance(&with));
        assert!(!has_clearance(&without), "__cf_bm is not the clearance");
        assert!(!has_clearance(&empty), "an empty clearance is not one");
    }

    #[test]
    fn a_session_without_a_clearance_says_so() {
        // Cookies and a user agent alone used to look like a working session,
        // and every download then failed behind Cloudflare.
        let dir = tempfile::tempdir().unwrap();
        let mut loom = Loom::open(dir.path()).unwrap();
        loom.config.nexus_cookies = Some("nexusmods_session=abc".into());
        loom.config.nexus_user_agent = Some("Mozilla/5.0".into());
        let status = loom.nexus_status().unwrap();
        assert_eq!(status.mode, "session", "the mode still says what is configured");
        let problem = status.problem.expect("a session with no clearance is reported");
        assert!(problem.contains("loom nexus login"), "the problem should say how to fix it");
    }
}
