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

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Context, Error, Result};
use crate::fsx;
use crate::library::{Game, Loom};
use crate::mods::{InstallOptions, ModMeta, NexusRef};
use crate::runtime::{Fit, RuntimeInfo, Verdict, fit};

pub use gql::{DlcRequirement, FacetCount, ModDetails, ModFile, ModRequirement, ModSummary, SearchFilter, SearchSort};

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
    /// Nexus requirements that are not already enabled. A plugin file is often
    /// not named after the mod, so each entry carries the Nexus name and mod id.
    /// This download does not install them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<DependencyWarning>,
}

/// A Nexus requirement the download did not satisfy.
#[derive(Debug, Clone, Serialize)]
pub struct DependencyWarning {
    /// `missing`, `disabled`, `external`, `dlc`, or `unknown`.
    pub status: &'static str,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mod_id: Option<u64>,
    /// Folder of the installed mod, when it is present but disabled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed_as: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// The author marks it optional ("optional, for the light version").
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
    /// One sentence. Names the Nexus mod, not a plugin file.
    pub message: String,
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
    /// An old or archived file: the author keeps these for earlier game versions.
    pub old: bool,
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
    /// Set when `recommended` is an old file: every current file is built for
    /// another game version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommended_note: Option<String>,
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
    /// Nexus requirements of this mod that are not already enabled.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<DependencyWarning>,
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

/// Rates every file of a page against the runtime and picks the one a download
/// would take, saying when that is an old file.
fn recommend(files: &mut [ModFile], rt: &RuntimeInfo) -> (Option<u64>, Option<String>) {
    let (recommended, note) = recommendation(files, rt);
    for f in files {
        f.fit = Some(file_fit(f, rt));
    }
    (recommended, note)
}

/// What a download without a `file_id` would take, and a line to show when
/// that needs care: the choice is an old build, or nothing says it fits.
fn recommendation(files: &[ModFile], rt: &RuntimeInfo) -> (Option<u64>, Option<String>) {
    let chosen = select_file(files, None, rt).ok();
    let recommended = chosen.map(|f| f.file_id);
    let note = match chosen {
        Some(f) if !is_current(f) => Some(old_note(f, rt)),
        Some(_) => None,
        None => {
            let current =
                files.iter().filter(|f| is_current(f) && matches!(f.category.as_str(), "MAIN" | "UPDATE")).count();
            (current > 0).then(|| {
                format!(
                    "no file of this mod states that it fits the game ({}); check the old files and pass file_id to install one",
                    rt.describe()
                )
            })
        }
    };
    (recommended, note)
}

/// The file to download: `file_id`; else the current main file that fits the
/// game's version and store (script extender mods ship one build per game
/// version); else the newest old file that fits (authors keep the builds for
/// earlier game versions there); else the newest main file, else the newest
/// current file.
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
    let main_wrong = !main.is_empty() && main.iter().all(|f| file_fit(f, rt).verdict == Verdict::Mismatch);
    let fits_game = best_fit(main.clone()).or_else(|| {
        // Every main file is for another version: look in the optional ones.
        main_wrong.then(|| best_fit(files.iter().filter(|f| f.category == "OPTIONAL").collect())).flatten()
    });
    // Old files are kept on purpose: when the current ones name another game
    // version, the build for this one is usually still there. Only the newest
    // old file counts (older ones are history, not a build to install), and it
    // has to say it fits: a silent old file is a guess.
    let newest_old =
        files.iter().filter(|f| matches!(f.category.as_str(), "OLD_VERSION" | "ARCHIVED")).max_by_key(|f| f.uploaded);
    let fits_old = match newest_old {
        Some(f)
            if fits_game.is_none() && (main.is_empty() || main_wrong) && file_fit(f, rt).verdict == Verdict::Match =>
        {
            Some(f)
        }
        _ => None,
    };
    let chosen = fits_game
        .or(fits_old)
        .or_else(|| newest(&|f| f.category == "MAIN"))
        .or_else(|| newest(&|f| is_current(f)))
        .or_else(|| newest(&|_| true))
        .ok_or_else(|| Error::invalid("the mod has no files to download"))?;
    // The newest file is a build for another version: installing it is how a
    // game ends up failing to start. Say so; `file_id` overrides.
    let verdict = file_fit(chosen, rt);
    if verdict.verdict == Verdict::Mismatch {
        return Err(Error::invalid(format!(
            "no file of this mod fits the game ({}), old ones included: {:?} is {}. Nothing was downloaded; \
             loom_nexus_files lists them all, and file_id installs one anyway",
            rt.describe(),
            chosen.name,
            verdict.reason
        )));
    }
    Ok(chosen)
}

/// Why an old file is the one to take, for listings and mod pages.
fn old_note(f: &ModFile, rt: &RuntimeInfo) -> String {
    format!(
        "every current file is built for another game version; the old {} build is the newest that fits the game ({})",
        f.version.as_deref().unwrap_or(f.name.as_str()),
        rt.describe()
    )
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

/// How many mods each category and each language has, under a filter.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SearchFacets {
    pub categories: Vec<FacetCount>,
    pub languages: Vec<FacetCount>,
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
    /// Every file, old ones included, each with its fit for this game.
    pub files: Vec<ModFile>,
    /// The file a download without a `file_id` takes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommended: Option<u64>,
    /// Set when `recommended` is an old file: every current file is built for
    /// another game version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recommended_note: Option<String>,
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
    ///
    /// A renewal writes the library file and the next download in this process
    /// has to see it, so a saved pair on disk wins over the copy in memory.
    fn nexus_session(&self) -> Option<www::Session> {
        let (cookies, user_agent) = self.stored_nexus_pair();
        let cookies = cookies.as_deref().map(str::trim).filter(|c| !c.is_empty())?;
        let user_agent = user_agent.as_deref().map(str::trim).filter(|u| !u.is_empty())?;
        Some(www::Session { cookies: cookies.to_owned(), user_agent: user_agent.to_owned() })
    }

    /// Saved cookies and the user agent they belong to. The file wins when it
    /// has a value, so a clearance renewed by another call is used immediately.
    fn stored_nexus_pair(&self) -> (Option<String>, Option<String>) {
        let disk = crate::config::Config::load(&self.home().join("config.toml")).unwrap_or_default();
        let pick = |disk: Option<String>, memory: &Option<String>| {
            disk.filter(|s| !s.trim().is_empty()).or_else(|| memory.clone().filter(|s| !s.trim().is_empty()))
        };
        (
            pick(disk.nexus_cookies, &self.config.nexus_cookies),
            pick(disk.nexus_user_agent, &self.config.nexus_user_agent),
        )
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
    ///
    /// When an account is already saved, this first asks Cloudflare for a new
    /// clearance in a guest window and returns without a password. The sign-in
    /// form opens only when that account is signed out.
    pub fn nexus_login(&mut self, opts: &login::Options) -> Result<login::Login> {
        if !opts.force
            && !crate::wsl::inside()
            && let Some(header) = self.stored_nexus_pair().0.filter(|s| !s.trim().is_empty())
        {
            match login::renew(opts, &header) {
                Ok(session) => return self.store_nexus_session(session, true),
                // A dead account, or cookies that never held one, is the only
                // reason to open the password form. A challenge that did not
                // finish is returned as-is.
                Err(e) if login::account_signed_out(&e) => {}
                Err(e) if matches!(&e, Error::Invalid(m) if m.contains("no account session")) => {}
                Err(e) => return Err(e),
            }
        }
        let session = login::capture(opts)?;
        self.store_nexus_session(session, false)
    }

    /// Asks Cloudflare for a new clearance using the saved account. Does not
    /// open the sign-in form; a signed-out account is an error.
    pub fn nexus_renew(&self, opts: &login::Options) -> Result<login::Login> {
        let header = self
            .stored_nexus_pair()
            .0
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| Error::invalid("no saved Nexus session to renew; sign in with `loom nexus login`"))?;
        let session = login::renew(opts, &header)?;
        self.store_nexus_session_file(&session)?;
        let live = self.nexus_probe();
        Ok(login::Login {
            names: session.names,
            user_agent: session.user_agent,
            has_clearance: session.has_clearance,
            live,
            delegated: crate::wsl::inside(),
            renewed: true,
        })
    }

    fn store_nexus_session(&mut self, session: login::Session, renewed: bool) -> Result<login::Login> {
        self.config.nexus_cookies = Some(session.header.clone());
        self.config.nexus_user_agent = Some(session.user_agent.clone());
        self.save_config()?;
        let live = self.nexus_probe();
        Ok(login::Login {
            names: session.names,
            user_agent: session.user_agent,
            has_clearance: session.has_clearance,
            live,
            delegated: crate::wsl::inside(),
            renewed,
        })
    }

    /// Writes the renewed pair to the library file. Download calls only have a
    /// shared reference, and [`Self::nexus_session`] reads this file back.
    fn store_nexus_session_file(&self, session: &login::Session) -> Result<()> {
        let path = self.home().join("config.toml");
        let mut config = crate::config::Config::load(&path).unwrap_or_else(|_| self.config.clone());
        config.nexus_cookies = Some(session.header.clone());
        config.nexus_user_agent = Some(session.user_agent.clone());
        if crate::wsl::inside() {
            config.openvfs_dir = config.openvfs_dir.map(|p| crate::wsl::to_windows(&p));
            config.tool_paths = config.tool_paths.iter().map(|p| crate::wsl::to_windows(p)).collect();
        }
        config.save(&path)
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
        } else if session.is_some() {
            // Whether the saved session still gets past Cloudflare is the only
            // question that matters, and the answer is not in the cookie jar:
            // Cloudflare only issues a clearance when it challenges, so a session
            // without one is normal and can still work. Ask the site.
            status.problem = None;
            if !self.nexus_probe() {
                status.problem = Some(
                    "Cloudflare is refusing the saved Nexus session, so downloads to \
                     www.nexusmods.com will fail — `loom nexus renew` asks for a new clearance \
                     without a password (`loom nexus login` if the account is signed out)"
                        .to_owned(),
                );
            }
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
        let filter = SearchFilter { query: Some(query.to_owned()), ..Default::default() };
        self.nexus_search_filtered(game, &filter, count)
    }

    /// Searches Nexus Mods for mods of a set-up game, narrowed by `filter`.
    pub fn nexus_search_filtered(&self, game: &str, filter: &SearchFilter, count: usize) -> Result<SearchResults> {
        let game = self.game(game)?;
        let domain = nexus_domain(&game)?;
        let (total, mods) = gql::search(&domain, filter, count.clamp(1, 50))?;
        Ok(SearchResults { total, mods })
    }

    /// How many mods each category and each language has, under `filter`.
    ///
    /// The counts leave out the filter's own category (or language), so the
    /// panel can say how many mods each choice would bring. `hint` is a
    /// category name the API accepts, used when no category is chosen.
    pub fn nexus_facets(&self, game: &str, filter: &SearchFilter, hint: &str) -> Result<SearchFacets> {
        let game = self.game(game)?;
        let domain = nexus_domain(&game)?;
        let hint = if hint.trim().is_empty() { "Miscellaneous" } else { hint };
        let categories = gql::facets(&domain, filter, gql::Facet::Category, hint)?;
        let languages = gql::facets(&domain, filter, gql::Facet::Language, hint)?;
        Ok(SearchFacets { categories, languages })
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
        let mut files = gql::files(&domain, gid, mod_id)?;
        let runtime = game.runtime();
        let (recommended, recommended_note) = recommend(&mut files, &runtime);
        Ok(ModPage { game: game.id().to_owned(), domain, mod_info, files, recommended, recommended_note })
    }

    /// Full structured details of a Nexus mod from its page URL
    /// (`https://www.nexusmods.com/<domain>/mods/<id>`).
    pub fn nexus_mod_by_url(&self, url: &str) -> Result<ModPage> {
        let parsed = NexusModUrl::parse(url)?;
        let found = self.game_for_domain(&parsed.domain).ok();
        let game_id = found.as_ref().map_or_else(|| parsed.domain.clone(), |g| g.id().to_owned());
        let gid = gql::game_id(&parsed.domain)?;
        let mod_info = gql::mod_details(&parsed.domain, gid, parsed.mod_id)?;
        let mut files = gql::files(&parsed.domain, gid, parsed.mod_id)?;
        let runtime = found.map(|g| g.runtime()).unwrap_or_default();
        let (recommended, recommended_note) = recommend(&mut files, &runtime);
        Ok(ModPage { game: game_id, domain: parsed.domain, mod_info, files, recommended, recommended_note })
    }

    /// A mod's files for choosing what to download: current and old files with
    /// plain-text descriptions, each rated against the game's version and
    /// store, and the one a download would take. `all` includes archived,
    /// removed and old files; old files fit earlier game versions and are the
    /// only place some mods keep their 1.6.x builds.
    pub fn nexus_file_list(&self, game: &str, mod_id: u64, all: bool) -> Result<FileListing> {
        let game = self.game(game)?;
        let domain = nexus_domain(&game)?;
        let gid = gql::game_id(&domain)?;
        let mod_info = gql::mod_info(&domain, gid, mod_id)?;
        let files = gql::files(&domain, gid, mod_id)?;
        let runtime = game.runtime();
        let (recommended, recommended_note) = recommendation(&files, &runtime);
        let hidden = if all { 0 } else { files.iter().filter(|f| !is_current(f)).count() };
        let entries = files.iter().filter(|f| all || is_current(f)).map(|f| entry_of(f, &runtime)).collect();
        Ok(FileListing {
            game: game.id().to_owned(),
            mod_info,
            runtime,
            recommended,
            recommended_note,
            files: entries,
            hidden,
        })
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
        Ok(self.prepare_download(game_id, mod_id, file_id, opts, progress)?.downloaded)
    }

    /// [`Self::nexus_download_with`] plus the page facts, so a batch can
    /// recompute requirement warnings after earlier items are installed.
    fn prepare_download(
        &self,
        game_id: &str,
        mod_id: u64,
        file_id: Option<u64>,
        opts: &DownloadOptions,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Prepared> {
        let game = self.game(game_id)?;
        let domain = nexus_domain(&game)?;
        let gid = gql::game_id(&domain)?;
        let page = PageFacts::load(&domain, gid, mod_id)?;
        check_expected(opts.expect.as_deref(), mod_id, page.summary.as_ref())?;
        let files = gql::files(&domain, gid, mod_id)?;
        let file = select_file(&files, file_id, &game.runtime())?.clone();
        let downloaded = self.fetch(&game, &domain, mod_id, &page, &file, opts, progress)?;
        Ok(Prepared { downloaded, page, file })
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
        let page = PageFacts::load(&parsed.domain, gid, parsed.mod_id)?;
        check_expected(opts.expect.as_deref(), parsed.mod_id, page.summary.as_ref())?;
        let files = gql::files(&parsed.domain, gid, parsed.mod_id)?;
        let file = select_file(&files, file_id.or(parsed.file_id), &game.runtime())?;
        self.fetch(&game, &parsed.domain, parsed.mod_id, &page, file, opts, progress)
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
        let mut page = PageFacts::default();
        let mut site_file = None;
        if let Ok(gid) = gql::game_id(&link.domain) {
            page = PageFacts::load(&link.domain, gid, link.mod_id)
                .unwrap_or_else(|_| PageFacts { requirements_unreadable: true, ..PageFacts::default() });
            site_file = gql::files(&link.domain, gid, link.mod_id)
                .ok()
                .and_then(|files| files.into_iter().find(|f| f.file_id == link.file_id));
        } else {
            page.requirements_unreadable = true;
        }
        check_expected(opts.expect.as_deref(), link.mod_id, page.summary.as_ref())?;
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
            fit: None,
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
        save_download(&game, &link.domain, link.mod_id, &page, &file, &uri, "nxm".into(), opts, progress)
    }

    /// Resolves the download URL (unless the archive is already in the
    /// downloads folder) and saves and installs it.
    #[allow(clippy::too_many_arguments)]
    fn fetch(
        &self,
        game: &Game,
        domain: &str,
        mod_id: u64,
        page: &PageFacts,
        file: &ModFile,
        opts: &DownloadOptions,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Downloaded> {
        // A cached archive needs no credentials and no network.
        let (uri, via) = if cached_archive(game, page.summary.as_ref(), mod_id, file).is_some() {
            (String::new(), "cache".to_owned())
        } else {
            self.resolve_uri_renewing(domain, mod_id, file)?
        };
        save_download(game, domain, mod_id, page, file, &uri, via, opts, progress)
    }

    /// Downloads several Nexus mods, up to [`BATCH_DOWNLOADS`] at a time, then
    /// installs the archives that arrived, in the requested order. Each new
    /// mod is inserted at the top, so the last item of the list wins file
    /// conflicts — the same order as installing one at a time.
    ///
    /// A failure that would hit every remaining mod (credentials, Cloudflare,
    /// a full disk) stops starting new downloads. Downloads already running
    /// finish, and archives that arrived are still installed. Mods never
    /// started are `skipped`. Any other failure is that item only.
    pub fn nexus_install_many(
        &self,
        game_id: &str,
        requests: &[InstallRequest],
        progress: &mut (dyn FnMut(u64, u64, Option<u64>) + Send),
    ) -> Result<Vec<BatchItem>> {
        let game = self.game(game_id)?;
        let domain = nexus_domain(&game)?;
        let progress = Mutex::new(progress);
        let fetched = run_bounded(requests.len(), BATCH_DOWNLOADS, |i, _stopped| {
            let request = &requests[i];
            let opts = DownloadOptions {
                install: false,
                choices: request.choices.clone(),
                no_fomod: false,
                expect: request.expect.clone(),
            };
            let id = request.mod_id;
            let mut report = |done, total| {
                let mut slot = locked(&progress);
                (*slot)(id, done, total);
            };
            match self.prepare_download(game_id, id, request.file_id, &opts, &mut report) {
                Ok(prepared) => Ok(prepared),
                Err(e) => {
                    let msg = e.to_string();
                    let fatal = batch_fatal(&msg);
                    Err((msg, fatal))
                }
            }
        });

        let runtime = game.runtime();
        let mut out = Vec::with_capacity(requests.len());
        let mut download_stop: Option<String> = None;
        let mut install_stop: Option<String> = None;
        for (request, slot) in requests.iter().zip(fetched) {
            match slot {
                None => {
                    let why = download_stop.clone().unwrap_or_else(|| "the batch stopped".into());
                    out.push(batch_skipped(request.mod_id, format!("not tried: {why}")));
                }
                Some(Err((msg, fatal))) => {
                    if fatal && download_stop.is_none() {
                        download_stop = Some(msg.clone());
                    }
                    out.push(BatchItem {
                        mod_id: request.mod_id,
                        status: "failed",
                        installed: None,
                        file: None,
                        dependencies: Vec::new(),
                        error: Some(msg),
                    });
                }
                Some(Ok(prepared)) => {
                    if let Some(why) = &install_stop {
                        out.push(BatchItem {
                            mod_id: request.mod_id,
                            status: "skipped",
                            installed: None,
                            file: Some(entry_of(&prepared.file, &runtime)),
                            dependencies: Vec::new(),
                            error: Some(format!("not installed: {why}")),
                        });
                        continue;
                    }
                    match install_fetched(&game, &domain, request, &prepared) {
                        Ok(installed) => {
                            let warnings = dependency_warnings(
                                &prepared.page.requirements,
                                &prepared.page.dlc_requirements,
                                &nexus_installs(&game, &domain),
                                prepared.page.requirements_unreadable,
                                is_vr(&game),
                            );
                            out.push(BatchItem {
                                mod_id: request.mod_id,
                                status: "installed",
                                installed: Some(installed),
                                file: Some(entry_of(&prepared.file, &runtime)),
                                dependencies: warnings,
                                error: None,
                            });
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            if batch_fatal(&msg) {
                                install_stop = Some(msg.clone());
                            }
                            out.push(BatchItem {
                                mod_id: request.mod_id,
                                status: "failed",
                                installed: None,
                                file: Some(entry_of(&prepared.file, &runtime)),
                                dependencies: Vec::new(),
                                error: Some(msg),
                            });
                        }
                    }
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

    /// [`Game::fomod_options_for_mod`], downloading the archive again from Nexus when it is gone: Loom
    /// deletes an archive once its mod is installed (see [`crate::config::Config::keep_downloads`]).
    pub fn fomod_options_for_mod(
        &self,
        game_id: &str,
        name: &str,
        choices: &[String],
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Option<crate::fomod::Outcome>> {
        let game = self.game(game_id)?;
        let meta = game.mod_meta(name)?;
        let gone = !meta.source.as_deref().is_some_and(|s| Path::new(s).exists());
        let Some((mod_id, Some(file_id))) = meta.nexus.as_ref().map(|n| (n.mod_id, n.file_id)).filter(|_| gone) else {
            return game.fomod_options_for_mod(name, choices);
        };
        let dl = DownloadOptions { install: false, ..DownloadOptions::default() };
        let d = self.nexus_download_with(game_id, mod_id, Some(file_id), &dl, progress)?;
        game.fomod_options(&d.archive, choices)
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

    /// [`Self::resolve_uri`], and on a Cloudflare refusal one attempt to mint a
    /// new clearance from the saved account before trying the link again.
    ///
    /// Parallel downloads share that one attempt. The others wait for it and
    /// then try the link once more, instead of failing on the stale clearance
    /// or opening a second browser.
    fn resolve_uri_renewing(&self, domain: &str, mod_id: u64, file: &ModFile) -> Result<(String, String)> {
        match self.resolve_uri(domain, mod_id, file) {
            Err(e) if e.to_string().contains("Cloudflare") => {
                let _guard = locked(&CLEARANCE_RENEW);
                if CLEARANCE_RENEW_TRIED.swap(true, Ordering::Relaxed) {
                    return self.resolve_uri(domain, mod_id, file);
                }
                let refresh = login::Options { timeout: Duration::from_secs(90), ..login::Options::default() };
                match self.nexus_renew(&refresh) {
                    Ok(done) if done.live => self.resolve_uri(domain, mod_id, file),
                    Ok(_) => Err(e),
                    Err(renew_err) => Err(renew_err),
                }
            }
            other => other,
        }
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

/// One clearance renewal per process. A refusal that survives it is not
/// retried, or a batch would open a browser for every mod. Never reset:
/// a later batch in this process does not open another window.
static CLEARANCE_RENEW_TRIED: AtomicBool = AtomicBool::new(false);

/// Serializes the single renewal so waiters block until it finishes.
static CLEARANCE_RENEW: Mutex<()> = Mutex::new(());

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// How many archives [`Loom::nexus_install_many`] downloads at once.
/// Nexus and Cloudflare, not the CPU, set the limit.
const BATCH_DOWNLOADS: usize = 4;

fn entry_of(f: &ModFile, rt: &RuntimeInfo) -> FileEntry {
    let fit = file_fit(f, rt);
    FileEntry {
        file_id: f.file_id,
        name: f.name.clone(),
        version: f.version.clone(),
        category: f.category.clone(),
        old: !is_current(f),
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

/// Bytes reserved by downloads that have not landed yet, keyed by the
/// downloads folder. Parallel checks would otherwise all see the same free
/// space and pass together.
fn disk_holds() -> &'static Mutex<HashMap<PathBuf, u64>> {
    static HOLDS: OnceLock<Mutex<HashMap<PathBuf, u64>>> = OnceLock::new();
    HOLDS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// One archive name at a time. Two jobs for the same file share `{base}.part`.
fn archive_locks() -> &'static Mutex<HashMap<String, Arc<Mutex<()>>>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Disk space held until the archive is on disk. Dropped on failure too, so
/// a later batch is not stuck with a reservation from a download that ended.
struct DiskHold {
    dir: PathBuf,
    bytes: u64,
}

impl Drop for DiskHold {
    fn drop(&mut self) {
        if self.bytes == 0 {
            return;
        }
        let mut held = locked(disk_holds());
        if let Some(n) = held.get_mut(&self.dir) {
            *n = n.saturating_sub(self.bytes);
            if *n == 0 {
                held.remove(&self.dir);
            }
        }
    }
}

/// Reserves `need` bytes against `free` minus what this process already
/// reserved for `dir`. The check and the add are one critical section.
/// `Err` is how many of those free bytes were still unreserved.
fn hold_bytes(dir: &Path, need: u64, free: u64) -> std::result::Result<DiskHold, u64> {
    if need == 0 {
        return Ok(DiskHold { dir: dir.to_path_buf(), bytes: 0 });
    }
    let mut held = locked(disk_holds());
    let used = held.get(dir).copied().unwrap_or(0);
    let available = free.saturating_sub(used);
    if available < need {
        return Err(available);
    }
    *held.entry(dir.to_path_buf()).or_default() += need;
    Ok(DiskHold { dir: dir.to_path_buf(), bytes: need })
}

/// Refuses a download the drive can't hold (archive, extracted copy and the
/// mod being built need roughly four times the archive). Parallel callers
/// share one reservation count, so they can't all pass on the same free space.
fn reserve_disk(game: &Game, file: &ModFile) -> Result<DiskHold> {
    let Some(size) = file.size else {
        return Ok(DiskHold { dir: game.downloads_dir(), bytes: 0 });
    };
    let need = size.saturating_mul(4);
    let dir = game.downloads_dir();
    let Some(free) = fsx::free_space(&dir) else {
        return Ok(DiskHold { dir, bytes: 0 });
    };
    hold_bytes(&dir, need, free).map_err(|available| {
        Error::invalid(format!(
            "not enough disk space: {:?} is {} and installing it needs about {} free, but only {} is free. \
             The downloads folder holds {}; loom_downloads_clean frees it (archives are downloaded again when needed)",
            file.name,
            gb(size),
            gb(need),
            gb(available),
            gb(fsx::dir_size(&dir))
        ))
    })
}

fn with_archive<T>(base: &str, body: impl FnOnce() -> T) -> T {
    let mutex = {
        let mut map = locked(archive_locks());
        map.entry(base.to_owned()).or_insert_with(|| Arc::new(Mutex::new(()))).clone()
    };
    let _guard = locked(&mutex);
    body()
}

/// The archive for `file`, downloading it when the folder doesn't have it.
/// The same archive name is locked for the whole write, and the cache is
/// checked again after the lock: two parallel jobs must not share one `.part`.
fn acquire_archive(
    game: &Game,
    mod_id: u64,
    page: &PageFacts,
    file: &ModFile,
    uri: &str,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(PathBuf, bool)> {
    let mod_info = page.summary.as_ref();
    if let Some(found) = cached_hit(game, mod_info, mod_id, file, progress) {
        return Ok(found);
    }
    let base = archive_base(mod_info.map_or(file.name.as_str(), |m| m.name.as_str()), mod_id, file.file_id);
    with_archive(&base, || {
        if let Some(found) = cached_hit(game, mod_info, mod_id, file, progress) {
            return Ok(found);
        }
        // Held until the rename, including when the download fails.
        let _hold = reserve_disk(game, file)?;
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
        Ok((dest, false))
    })
}

fn cached_hit(
    game: &Game,
    mod_info: Option<&ModSummary>,
    mod_id: u64,
    file: &ModFile,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Option<(PathBuf, bool)> {
    let p = cached_archive(game, mod_info, mod_id, file)?;
    let len = std::fs::metadata(&p).map_or(0, |m| m.len());
    progress(len, Some(len));
    Some((p, true))
}

type JobResult<T> = std::result::Result<T, (String, bool)>;

/// Runs `work` for `0..count` with at most `limit` calls in flight.
///
/// `work` returns `Err((message, fatal))` for a failed item. A fatal error
/// stops claiming new indexes (the `AtomicBool` is set, and `work` may set it
/// itself before returning). Indexes never claimed stay `None`. In-flight
/// calls finish and keep their results. The vector is in index order.
fn run_bounded<T, F>(count: usize, limit: usize, work: F) -> Vec<Option<JobResult<T>>>
where
    T: Send,
    F: Fn(usize, &AtomicBool) -> JobResult<T> + Sync,
{
    if count == 0 {
        return Vec::new();
    }
    let limit = limit.max(1).min(count);
    let slots: Vec<Mutex<Option<JobResult<T>>>> = (0..count).map(|_| Mutex::new(None)).collect();
    let next = Mutex::new(0usize);
    let stopped = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..limit {
            scope.spawn(|| {
                loop {
                    let i = {
                        let mut n = locked(&next);
                        if stopped.load(Ordering::Acquire) || *n >= count {
                            break;
                        }
                        let i = *n;
                        *n += 1;
                        i
                    };
                    let result = work(i, &stopped);
                    if let Err((_, true)) = &result {
                        let _claim = locked(&next);
                        stopped.store(true, Ordering::Release);
                    }
                    *locked(&slots[i]) = Some(result);
                }
            });
        }
    });
    slots.into_iter().map(|slot| slot.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner)).collect()
}

fn batch_fatal(msg: &str) -> bool {
    msg.contains("Cloudflare")
        || msg.contains("downloads are not set up")
        || msg.contains("needs a Nexus credential")
        || msg.contains("not enough disk space")
        || msg.contains("refused the download link")
        || msg.contains("saved Nexus account is signed out")
        || msg.contains("no saved Nexus session")
}

fn batch_skipped(mod_id: u64, error: String) -> BatchItem {
    BatchItem { mod_id, status: "skipped", installed: None, file: None, dependencies: Vec::new(), error: Some(error) }
}

/// The mod a Nexus file installs as. Main files (and old builds of them)
/// take the mod's name, so installing another replaces it. Optional,
/// miscellaneous and update files are add-ons next to it (PDBs, patches,
/// extra presets): each gets its own mod and does not wipe the main file
/// out. On Nexus most updates are patches meant to go over the main file
/// (SkyHUD's); one that is a full copy only wins the files it shares with it.
/// A mod with several main files (Icy Mesh Remaster's meshes and plugin)
/// keeps each: `other_main` says the mod's name already holds another one.
fn install_name(mod_name: Option<&str>, file: &ModFile, other_main: bool) -> Option<String> {
    let base = mod_name.filter(|n| crate::paths::is_safe_name(n))?;
    let add_on = other_main || matches!(file.category.as_str(), "OPTIONAL" | "MISCELLANEOUS" | "UPDATE");
    let file_name = file.name.trim();
    if add_on && !file_name.is_empty() && !file_name.eq_ignore_ascii_case(base) {
        // "Icy Mesh Remaster - Meshes" already says whose it is.
        let name = if file_name.to_lowercase().starts_with(&base.to_lowercase()) {
            file_name.to_owned()
        } else {
            format!("{base} - {file_name}")
        };
        if crate::paths::is_safe_name(&name) {
            return Some(name);
        }
    }
    Some(base.to_owned())
}

/// Whether the mod installed under `mod_name` came from another file of
/// mod `mod_id` than `file` (by its Nexus file name), so `file` must not replace it.
fn holds_other_main(game: &Game, mod_name: Option<&str>, mod_id: u64, file: &ModFile) -> bool {
    let Some(nexus) = mod_name.and_then(|n| game.mod_meta(n).ok()).and_then(|m| m.nexus) else {
        return false;
    };
    nexus.mod_id == mod_id
        && nexus.file_name.as_deref().is_some_and(|f| !f.trim().eq_ignore_ascii_case(file.name.trim()))
}

fn install_fetched(
    game: &Game,
    domain: &str,
    request: &InstallRequest,
    prepared: &Prepared,
) -> Result<crate::mods::Installed> {
    let mod_info = prepared.downloaded.mod_info.as_ref();
    let file = &prepared.file;
    let opts = InstallOptions {
        name: install_name(
            mod_info.map(|m| m.name.as_str()),
            file,
            holds_other_main(game, mod_info.map(|m| m.name.as_str()), request.mod_id, file),
        ),
        replace: true,
        meta: ModMeta {
            version: file.version.clone().or_else(|| mod_info.and_then(|m| m.version.clone())),
            nexus: Some(NexusRef {
                game: domain.to_owned(),
                mod_id: request.mod_id,
                file_id: Some(file.file_id),
                file_name: Some(file.name.clone()).filter(|n| !n.trim().is_empty()),
            }),
            ..ModMeta::default()
        },
        choices: request.choices.clone(),
        no_fomod: false,
    };
    game.install_mod(&prepared.downloaded.archive, &opts)
}

/// Streams `uri` into the game's `downloads/` (unless that archive is already
/// there) and installs it, setting Nexus metadata so `loom mods` and the
/// desktop app show the source.
#[allow(clippy::too_many_arguments)]
fn save_download(
    game: &Game,
    domain: &str,
    mod_id: u64,
    page: &PageFacts,
    file: &ModFile,
    uri: &str,
    via: String,
    opts: &DownloadOptions,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Downloaded> {
    let mod_info = page.summary.as_ref();
    let (archive, cached) = acquire_archive(game, mod_id, page, file, uri, progress)?;
    let installed = if opts.install {
        let install = InstallOptions {
            name: install_name(
                mod_info.map(|m| m.name.as_str()),
                file,
                holds_other_main(game, mod_info.map(|m| m.name.as_str()), mod_id, file),
            ),
            replace: true,
            meta: ModMeta {
                version: file.version.clone().or_else(|| mod_info.and_then(|m| m.version.clone())),
                nexus: Some(NexusRef {
                    game: domain.to_owned(),
                    mod_id,
                    file_id: Some(file.file_id),
                    file_name: Some(file.name.clone()).filter(|n| !n.trim().is_empty()),
                }),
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
        dependencies: dependency_warnings(
            &page.requirements,
            &page.dlc_requirements,
            &nexus_installs(game, domain),
            page.requirements_unreadable,
            is_vr(game),
        ),
    })
}

/// The game is a VR edition (`skyrimvr`, `fallout4vr`).
fn is_vr(game: &Game) -> bool {
    game.id().ends_with("vr")
}

/// A download kept aside from its install, so a batch can install in order.
struct Prepared {
    downloaded: Downloaded,
    page: PageFacts,
    file: ModFile,
}

/// What the page said about a mod, plus whether that list could be read.
#[derive(Default)]
struct PageFacts {
    summary: Option<ModSummary>,
    requirements: Vec<ModRequirement>,
    dlc_requirements: Vec<DlcRequirement>,
    /// The requirements query failed. The download still proceeds.
    requirements_unreadable: bool,
}

impl PageFacts {
    /// The mod page. A missing mod is an error; a requirements query that
    /// fails is recorded and does not stop the download.
    fn load(domain: &str, gid: u64, mod_id: u64) -> Result<Self> {
        let summary = gql::mod_info(domain, gid, mod_id)?;
        let mut page = Self { summary: Some(summary), ..Self::default() };
        match gql::requirements(domain, gid, mod_id) {
            Ok((requirements, dlc)) => {
                page.requirements = requirements;
                page.dlc_requirements = dlc;
            }
            Err(_) => page.requirements_unreadable = true,
        }
        Ok(page)
    }
}

/// Nexus mod id → (enabled, folder name) for mods installed in this game.
fn nexus_installs(game: &Game, domain: &str) -> HashMap<u64, (bool, String)> {
    let mut out = HashMap::new();
    let Ok(mods) = game.mods() else { return out };
    for m in mods {
        let Some(nx) = m.meta.nexus else { continue };
        if !nx.game.eq_ignore_ascii_case(domain) {
            continue;
        }
        match out.get_mut(&nx.mod_id) {
            Some((enabled, name)) if m.enabled && !*enabled => {
                *enabled = true;
                *name = m.name;
            }
            Some(_) => {}
            None => {
                out.insert(nx.mod_id, (m.enabled, m.name));
            }
        }
    }
    out
}

/// `word` in `text` (lowercase) with no letter or digit glued to either side.
fn has_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + word.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// A requirement for the VR edition only (SKSEVR, VR Address Library, "for VR
/// users"), or one that says it is not needed for VR, seen from a game that is
/// (`vr`) or isn't the VR edition. Authors list both editions' needs on one page.
fn for_other_edition(r: &ModRequirement, vr: bool) -> bool {
    let name = r.name.to_lowercase();
    let notes = r.notes.as_deref().unwrap_or("").to_lowercase();
    let vr_only = has_word(&name, "vr")
        || name.contains("sksevr")
        || ["for vr", "vr only", "vr version", "skyrim vr", "vr users"].iter().any(|p| notes.contains(p))
            && !["se", "ae", "special edition", "anniversary"].iter().any(|w| has_word(&notes, w));
    let not_vr = ["not for vr", "not needed for vr", "not vr"].iter().any(|p| notes.contains(p));
    if vr { not_vr } else { vr_only && !not_vr }
}

/// Requirements that still need a person: not installed, disabled, hosted
/// outside Nexus, or a DLC. An enabled Nexus mod is left out, and so is one
/// for the other edition of the game (VR or not, `vr`).
fn dependency_warnings(
    requirements: &[ModRequirement],
    dlc: &[DlcRequirement],
    installed: &HashMap<u64, (bool, String)>,
    unreadable: bool,
    vr: bool,
) -> Vec<DependencyWarning> {
    let mut out = Vec::new();
    if unreadable {
        out.push(DependencyWarning {
            status: "unknown",
            name: String::new(),
            mod_id: None,
            installed_as: None,
            url: None,
            notes: None,
            optional: false,
            message: "could not read this mod's Nexus requirements".into(),
        });
    }
    for r in requirements.iter().filter(|r| !for_other_edition(r, vr)) {
        let optional = r.notes.as_deref().is_some_and(|n| has_word(&n.to_lowercase(), "optional"));
        let outside = r.external || r.mod_id.is_none();
        if outside {
            let mut message = format!("Nexus requires \"{}\" from outside Nexus", r.name);
            if let Some(url) = &r.url {
                message.push(' ');
                message.push_str(url);
            }
            if let Some(notes) = &r.notes {
                message.push_str(" — ");
                message.push_str(notes);
            }
            message.push_str(". Its files may not be named after the mod.");
            out.push(DependencyWarning {
                status: "external",
                name: r.name.clone(),
                mod_id: r.mod_id,
                installed_as: None,
                url: r.url.clone(),
                notes: r.notes.clone(),
                optional,
                message,
            });
            continue;
        }
        let id = r.mod_id.expect("mod id");
        match installed.get(&id) {
            Some((true, _)) => {}
            Some((false, folder)) => out.push(DependencyWarning {
                status: "disabled",
                name: r.name.clone(),
                mod_id: Some(id),
                installed_as: Some(folder.clone()),
                url: r.url.clone(),
                notes: r.notes.clone(),
                optional,
                message: format!("Nexus requires \"{}\" (mod {id}), installed as \"{folder}\" but disabled", r.name),
            }),
            None => {
                let mut message = format!(
                    "Nexus requires \"{}\" (mod {id}), which is not installed. Its plugin file may not be named after the mod.",
                    r.name
                );
                if let Some(url) = &r.url {
                    message.push(' ');
                    message.push_str(url);
                }
                if let Some(notes) = &r.notes {
                    message.push_str(" — ");
                    message.push_str(notes);
                }
                out.push(DependencyWarning {
                    status: "missing",
                    name: r.name.clone(),
                    mod_id: Some(id),
                    installed_as: None,
                    url: r.url.clone(),
                    notes: r.notes.clone(),
                    optional,
                    message,
                });
            }
        }
    }
    for d in dlc {
        let mut message =
            format!("Nexus requires the DLC \"{}\". Loom does not check whether this game has it.", d.name);
        if let Some(notes) = &d.notes {
            message.push(' ');
            message.push_str(notes);
        }
        out.push(DependencyWarning {
            status: "dlc",
            name: d.name.clone(),
            mod_id: None,
            installed_as: None,
            url: None,
            notes: d.notes.clone(),
            optional: false,
            message,
        });
    }
    out
}

/// What a clean of the downloads folder removed.
#[derive(Debug, Clone, Serialize)]
pub struct Cleaned {
    pub removed: usize,
    pub bytes: u64,
}

/// Where a game's disk space goes in its library, counted the way the drive counts it.
#[derive(Debug, Clone, Serialize)]
pub struct DiskUsage {
    /// The installed mods: what the game uses.
    pub mods: u64,
    /// Archives in the downloads folder. The installed mods don't need them; [`Game::clean_downloads`]
    /// frees this.
    pub downloads: u64,
    pub download_files: usize,
    /// What the game and its tools wrote while running, in the active profile.
    pub overwrite: u64,
    /// Free space left on the drive holding the library.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free: Option<u64>,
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

    /// How much space the mods, the downloaded archives and the overwrite folder take.
    pub fn disk_usage(&self) -> Result<DiskUsage> {
        let downloads = self.downloads()?;
        Ok(DiskUsage {
            mods: fsx::dir_size(&self.mods_dir()),
            downloads: downloads.iter().map(|d| d.bytes).sum(),
            download_files: downloads.len(),
            overwrite: fsx::dir_size(&self.overwrite_dir()),
            free: fsx::free_space(self.library_dir()),
        })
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

/// Bytes asked for per request. ureq has no idle timeout, only a total one
/// per body, so a big file is fetched in blocks that each get [`BLOCK_TIME`].
const BLOCK: u64 = 32 << 20;
/// How long one block may take. A block that runs out keeps what it got and
/// the next request resumes there, so slow links still finish.
const BLOCK_TIME: Duration = Duration::from_secs(120);
/// Requests in a row that bring no bytes before the download gives up.
const MAX_STALLS: u32 = 3;

/// Streams `url` to `dest` (via a `.part` file, resuming a partial one with
/// `Range`), reporting bytes done/total. A connection that stops sending is
/// dropped and resumed instead of hanging.
pub fn download(url: &str, dest: &Path, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<()> {
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p).ctx(|| format!("creating {}", p.display()))?;
    }
    let part = dest.with_extension("part");
    let mut stalls = 0;
    let mut restarted = false;
    loop {
        let before = std::fs::metadata(&part).map_or(0, |m| m.len());
        match download_block(url, dest, progress) {
            Ok(Outcome::Done) => return Ok(()),
            Ok(Outcome::More) => stalls = 0,
            Ok(Outcome::RangeRefused) if !restarted => {
                // The partial file is not useful (server replaced the file):
                // start over.
                std::fs::remove_file(&part).ok();
                restarted = true;
            }
            Ok(Outcome::RangeRefused) => {
                return Err(Error::Network(format!("download: the server refuses to resume {url}")));
            }
            Err(Error::Network(e)) if e.starts_with("download: HTTP") => return Err(Error::Network(e)),
            Err(Error::Network(e)) => {
                if std::fs::metadata(&part).map_or(0, |m| m.len()) > before {
                    stalls = 0;
                } else {
                    stalls += 1;
                    if stalls >= MAX_STALLS {
                        return Err(Error::Network(format!("{e} (no data for {MAX_STALLS} tries in a row)")));
                    }
                }
            }
            Err(e) => return Err(e),
        }
    }
}

enum Outcome {
    Done,
    /// A block arrived; the file is not complete yet.
    More,
    RangeRefused,
}

/// Fetches the next block of `url` after what `.part` already holds.
fn download_block(url: &str, dest: &Path, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<Outcome> {
    let part = dest.with_extension("part");
    let mut done = std::fs::metadata(&part).map_or(0, |m| m.len());
    let clean_url = sanitize_uri(url);
    let req = download_agent()
        .get(&clean_url)
        .header("user-agent", USER_AGENT)
        .header("range", format!("bytes={done}-{}", done + BLOCK - 1))
        .config()
        .timeout_recv_body(Some(BLOCK_TIME))
        .build();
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
        // The server ignores `Range` and sends the whole file: no blocks, so
        // no body budget either (it would cut a big file short every time).
        drop(resp);
        return download_whole(&clean_url, url, dest, progress);
    }
    let total = resp
        .headers()
        .get("content-range")
        .and_then(|v| v.to_str().ok())
        .and_then(content_range_total)
        .or_else(|| resp.body().content_length().map(|len| len + done));
    let mut out = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&part)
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
    match total {
        Some(total) if done < total => Ok(Outcome::More),
        _ => {
            std::fs::rename(&part, dest).ctx(|| format!("saving {}", dest.display()))?;
            Ok(Outcome::Done)
        }
    }
}

/// One plain `GET` for a server that does not do `Range`.
fn download_whole(
    clean_url: &str,
    url: &str,
    dest: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Outcome> {
    let part = dest.with_extension("part");
    let mut done = 0;
    let mut resp = download_agent()
        .get(clean_url)
        .header("user-agent", USER_AGENT)
        .call()
        .map_err(|e| Error::Network(format!("download: {e}")))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(Error::Network(format!("download: HTTP {status} from {url}")));
    }
    let total = resp.body().content_length();
    let mut out = std::fs::File::create(&part).ctx(|| format!("creating {}", part.display()))?;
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
            fit: None,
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
    fn an_old_build_is_used_when_the_current_ones_are_for_another_version() {
        // Better Third Person Selection: 0.9.0 is built for 1.7.99, while the
        // author kept 0.8.x in old files, labelled "v1.5.x / v1.6.x".
        let files = vec![
            named(1, "OLD_VERSION", 100, "BTPS 0.8.8", "For game versions v1.5.x / v1.6.x"),
            named(2, "MAIN", 300, "BTPS 0.9.0", "For game versions 1.7.99 / 1.7.104"),
            named(3, "OLD_VERSION", 200, "BTPS 0.8.9", "For game versions v1.5.x / v1.6.x"),
        ];
        assert_eq!(select_file(&files, None, &gog_1179()).unwrap().file_id, 3);
        assert_eq!(
            old_note(&files[2], &gog_1179()),
            "every current file is built for another game version; the old BTPS 0.8.9 build is the newest that fits the game (1.6.1179, Gog)"
        );
        // With no runtime information it is the newest main file, as before.
        assert_eq!(select_file(&files, None, &RuntimeInfo::default()).unwrap().file_id, 2);
    }

    #[test]
    fn a_silent_newest_old_file_is_not_guessed() {
        // Blade and Blunt: 4.0.2 is the newest old file and says nothing about
        // the game version; 3.8.3 fits but is older. Recommending either would
        // be a guess, so the download is refused and the listing decides.
        let files = vec![
            named(1, "OLD_VERSION", 100, "Blade and Blunt 3.8.3", "The last pre-4.0 file."),
            named(2, "OLD_VERSION", 300, "Blade and Blunt 4.0.2", "A large update. Read the docs."),
            named(3, "MAIN", 400, "Blade and Blunt", "Updated for Skyrim 1.7.104"),
        ];
        let err = select_file(&files, None, &gog_1179()).unwrap_err().to_string();
        assert!(err.contains("no file of this mod fits") && err.contains("file_id"), "{err}");
        assert_eq!(select_file(&files, Some(1), &gog_1179()).unwrap().file_id, 1);
    }

    #[test]
    fn optional_files_and_updates_install_next_to_the_main_one() {
        let main = named(1, "MAIN", 10, "CrashLogger", "");
        let pdbs = named(2, "OPTIONAL", 11, "Skyrim PDBs", "");
        let update = named(3, "UPDATE", 12, "CrashLogger", "");
        let mod_name = Some("Crash Logger SSE AE VR");
        assert_eq!(install_name(mod_name, &main, false).as_deref(), Some("Crash Logger SSE AE VR"));
        assert_eq!(install_name(mod_name, &update, false).as_deref(), Some("Crash Logger SSE AE VR - CrashLogger"));
        assert_eq!(install_name(mod_name, &pdbs, false).as_deref(), Some("Crash Logger SSE AE VR - Skyrim PDBs"));
        assert_eq!(install_name(None, &pdbs, false), None);
    }

    #[test]
    fn a_second_main_file_does_not_replace_the_first() {
        let w = crate::testutil::world();
        let src = w.folder("imr", &[("meshes/ice.nif", b"n")]);
        let meshes = named(1, "MAIN", 10, "Icy Mesh Remaster - Meshes", "");
        let fixes = named(2, "MAIN", 11, "Icy Mesh Remaster - IcyFixes", "");
        let base = Some("Icy Mesh Remaster");
        let opts = InstallOptions {
            name: base.map(str::to_owned),
            meta: ModMeta {
                nexus: Some(NexusRef {
                    game: "skyrimspecialedition".into(),
                    mod_id: 73381,
                    file_id: Some(1),
                    file_name: Some(meshes.name.clone()),
                }),
                ..ModMeta::default()
            },
            ..InstallOptions::default()
        };
        w.game.install_mod(&src, &opts).unwrap();
        // Another main file of the same mod gets its own name...
        assert!(holds_other_main(&w.game, base, 73381, &fixes));
        assert_eq!(install_name(base, &fixes, true).as_deref(), Some("Icy Mesh Remaster - IcyFixes"));
        // ...a new build of the same file replaces it, as does another mod's file.
        assert!(!holds_other_main(&w.game, base, 73381, &meshes));
        assert!(!holds_other_main(&w.game, base, 1, &fixes));
    }

    #[test]
    fn a_silent_current_file_is_not_replaced_by_an_old_one() {
        let files = vec![
            named(1, "MAIN", 300, "Mod", "Textures and meshes"),
            named(2, "OLD_VERSION", 100, "Mod 1.6", "For game versions v1.5.x / v1.6.x"),
        ];
        assert_eq!(select_file(&files, None, &gog_1179()).unwrap().file_id, 1);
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
    fn a_library_with_no_credentials_says_what_to_do() {
        // No session means no probe, so this stays offline.
        let dir = tempfile::tempdir().unwrap();
        let loom = Loom::open(dir.path()).unwrap();
        let status = loom.nexus_status().unwrap();
        assert_eq!(status.mode, "none");
        assert!(status.problem.is_some_and(|p| p.contains("not set up")));
    }

    fn req(id: Option<u64>, name: &str, external: bool) -> ModRequirement {
        ModRequirement { mod_id: id, name: name.into(), external, url: None, notes: None }
    }

    #[test]
    fn a_download_names_requirements_the_plugin_file_does_not() {
        let installed = HashMap::from([(12604u64, (true, "SkyUI".into())), (598u64, (false, "Some Folder".into()))]);
        let warnings = dependency_warnings(
            &[
                req(Some(12604), "SkyUI", false),
                req(Some(13048), "PapyrusUtil SE", false),
                req(Some(598), "CBBE", false),
                req(None, "SKSE", true),
            ],
            &[DlcRequirement { id: "1".into(), name: "Dawnguard".into(), notes: None }],
            &installed,
            false,
            false,
        );
        let messages: Vec<&str> = warnings.iter().map(|w| w.message.as_str()).collect();
        assert!(!messages.iter().any(|m| m.contains("SkyUI")), "an enabled mod is not a warning");
        assert!(
            messages.iter().any(|m| m.contains("PapyrusUtil SE") && m.contains("13048") && m.contains("not installed"))
        );
        assert!(messages.iter().any(|m| m.contains("CBBE") && m.contains("Some Folder") && m.contains("disabled")));
        assert!(messages.iter().any(|m| m.contains("SKSE") && m.contains("outside Nexus")));
        assert!(messages.iter().any(|m| m.contains("Dawnguard")));
        assert_eq!(warnings.iter().find(|w| w.mod_id == Some(13048)).map(|w| w.status), Some("missing"));
    }

    #[test]
    fn requirements_of_the_other_edition_are_left_out() {
        let noted =
            |id, name: &str, notes: &str| ModRequirement { notes: Some(notes.into()), ..req(Some(id), name, false) };
        let reqs = [
            req(Some(30457), "Skyrim Script Extender for VR (SKSEVR)", false),
            req(Some(58101), "VR Address Library for SKSEVR", false),
            noted(30379, "Skyrim Script Extender (SKSE64)", "For SE and AE"),
            noted(1, "Some Library", "For VR version users."),
            noted(2, "Shared Library", "Needed for SE, AE and VR"),
            noted(100_570, "Dynamic Block Hit", "optional, block hit animations won't work without it"),
        ];
        let flat = dependency_warnings(&reqs, &[], &HashMap::new(), false, false);
        let ids: Vec<u64> = flat.iter().filter_map(|w| w.mod_id).collect();
        assert_eq!(ids, vec![30379, 2, 100_570]);
        assert!(flat.iter().find(|w| w.mod_id == Some(100_570)).unwrap().optional);
        assert!(!flat.iter().find(|w| w.mod_id == Some(30379)).unwrap().optional);
        // A VR game keeps them all.
        assert_eq!(dependency_warnings(&reqs, &[], &HashMap::new(), false, true).len(), 6);
    }

    #[test]
    fn an_unreadable_requirement_list_is_itself_a_warning() {
        let warnings = dependency_warnings(&[], &[], &HashMap::new(), true, false);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].message.contains("could not read"));
    }

    #[test]
    fn an_empty_batch_runs_nothing() {
        let results = run_bounded(0, BATCH_DOWNLOADS, |i, _| Ok::<usize, (String, bool)>(i));
        assert_eq!(results.len(), 0);
    }

    #[test]
    fn one_batch_item_keeps_its_place() {
        let results = run_bounded(1, BATCH_DOWNLOADS, |i, _| Ok::<usize, (String, bool)>(i));
        assert_eq!(results.len(), 1);
        assert!(matches!(results[0], Some(Ok(0))));
    }

    #[test]
    fn batch_results_stay_in_request_order_and_overlap_is_capped() {
        use std::sync::atomic::AtomicUsize;
        let inflight = AtomicUsize::new(0);
        let max = AtomicUsize::new(0);
        let wave = AtomicUsize::new(0);
        let go = AtomicBool::new(false);
        let results = run_bounded(6, BATCH_DOWNLOADS, |i, _| {
            let n = inflight.fetch_add(1, Ordering::SeqCst) + 1;
            max.fetch_max(n, Ordering::SeqCst);
            let w = wave.fetch_add(1, Ordering::SeqCst) + 1;
            if w == BATCH_DOWNLOADS {
                go.store(true, Ordering::SeqCst);
            }
            if w <= BATCH_DOWNLOADS {
                while !go.load(Ordering::SeqCst) {
                    std::thread::yield_now();
                }
            }
            inflight.fetch_sub(1, Ordering::SeqCst);
            Ok::<usize, (String, bool)>(i)
        });
        assert_eq!(max.load(Ordering::SeqCst), BATCH_DOWNLOADS);
        let got: Vec<_> = results.into_iter().map(|slot| slot.unwrap().unwrap()).collect();
        assert_eq!(got, vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn a_fatal_item_stops_unstarted_work_and_keeps_the_one_in_flight() {
        let barrier = std::sync::Barrier::new(2);
        let results = run_bounded(5, 2, |i, stopped| {
            barrier.wait();
            if i == 0 {
                stopped.store(true, Ordering::SeqCst);
                Err(("Cloudflare refused the download".into(), true))
            } else {
                while !stopped.load(Ordering::SeqCst) {
                    std::thread::yield_now();
                }
                Ok(i)
            }
        });
        assert!(matches!(&results[0], Some(Err((msg, true))) if msg.contains("Cloudflare")));
        assert!(matches!(results[1], Some(Ok(1))));
        assert!(results[2..].iter().all(Option::is_none));
    }

    #[test]
    fn a_ordinary_failure_does_not_stop_the_batch() {
        let results = run_bounded(3, 2, |i, _| if i == 1 { Err(("missing name".into(), false)) } else { Ok(i) });
        assert!(matches!(results[0], Some(Ok(0))));
        assert!(matches!(&results[1], Some(Err((msg, false))) if msg == "missing name"));
        assert!(matches!(results[2], Some(Ok(2))));
    }

    #[test]
    fn parallel_reservations_cannot_oversubscribe_one_disk() {
        use std::sync::atomic::AtomicUsize;
        let dir = PathBuf::from("loom-test-parallel-reserve");
        let wins = AtomicUsize::new(0);
        let kept = Mutex::new(Vec::new());
        let barrier = std::sync::Barrier::new(3);
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    barrier.wait();
                    if let Ok(hold) = hold_bytes(&dir, 40, 100) {
                        wins.fetch_add(1, Ordering::SeqCst);
                        locked(&kept).push(hold);
                    }
                });
            }
        });
        assert_eq!(wins.load(Ordering::SeqCst), 2);
        locked(&kept).clear();
        assert!(hold_bytes(&dir, 40, 100).is_ok());
    }

    #[test]
    fn a_dropped_download_resumes_where_it_stopped() {
        use std::io::{BufRead, BufReader};
        let body: Vec<u8> = (0..200u8).collect();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file.7z", listener.local_addr().unwrap());
        let file = body.clone();
        let server = std::thread::spawn(move || {
            let mut ranges = Vec::new();
            for (n, conn) in listener.incoming().take(2).enumerate() {
                let mut conn = conn.unwrap();
                let mut reader = BufReader::new(conn.try_clone().unwrap());
                let mut from = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(r) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        from = r.split('-').next().unwrap().trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                }
                ranges.push(from);
                let rest = &file[from..];
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{}\r\n\r\n",
                    rest.len(),
                    file.len() - 1,
                    file.len()
                );
                conn.write_all(head.as_bytes()).unwrap();
                // The first connection dies halfway through.
                let send = if n == 0 { &rest[..rest.len() / 2] } else { rest };
                conn.write_all(send).unwrap();
            }
            ranges
        });
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("file.7z");
        download(&url, &dest, &mut |_, _| {}).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert_eq!(server.join().unwrap(), vec![0, 100]);
    }

    #[test]
    fn a_finished_download_releases_its_disk_hold() {
        let dir = PathBuf::from("loom-test-release-hold");
        let first = hold_bytes(&dir, 80, 100).expect("first reservation");
        assert!(hold_bytes(&dir, 80, 100).is_err());
        drop(first);
        let again = hold_bytes(&dir, 80, 100).expect("released");
        drop(again);
    }

    #[test]
    fn one_archive_name_is_written_by_one_thread() {
        use std::sync::atomic::AtomicUsize;
        let current = AtomicUsize::new(0);
        let overlap = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    with_archive("loom-test-same-archive", || {
                        let n = current.fetch_add(1, Ordering::SeqCst) + 1;
                        if n > 1 {
                            overlap.fetch_add(1, Ordering::SeqCst);
                        }
                        std::thread::sleep(std::time::Duration::from_millis(40));
                        current.fetch_sub(1, Ordering::SeqCst);
                    });
                });
            }
        });
        assert_eq!(overlap.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn different_archive_names_download_together() {
        use std::sync::atomic::AtomicUsize;
        let arrived = AtomicUsize::new(0);
        let go = AtomicBool::new(false);
        std::thread::scope(|scope| {
            for base in ["loom-test-archive-a", "loom-test-archive-b"] {
                let arrived = &arrived;
                let go = &go;
                scope.spawn(move || {
                    with_archive(base, || {
                        let seen = arrived.fetch_add(1, Ordering::SeqCst) + 1;
                        if seen == 2 {
                            go.store(true, Ordering::SeqCst);
                        }
                        while !go.load(Ordering::SeqCst) {
                            std::thread::yield_now();
                        }
                    });
                });
            }
        });
        assert!(go.load(Ordering::SeqCst));
    }
}
