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

mod gql;
mod www;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Context, Error, Result};
use crate::library::{Game, Loom};
use crate::mods::{InstallOptions, ModMeta, NexusRef};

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
        let rest = u
            .strip_prefix("https://")
            .or_else(|| u.strip_prefix("http://"))
            .unwrap_or(u);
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
    resp.body_mut()
        .as_reader()
        .read_to_end(&mut body)
        .map_err(|e| Error::Network(format!("Nexus API: {e}")))?;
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
                "saved Nexus cookies have no user agent — capture the session again in Settings → Nexus Mods"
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
        let game_id = self
            .game_for_domain(&parsed.domain)
            .map_or_else(|_| parsed.domain.clone(), |g| g.id().to_owned());
        let gid = gql::game_id(&parsed.domain)?;
        let mod_info = gql::mod_details(&parsed.domain, gid, parsed.mod_id)?;
        let files = gql::files(&parsed.domain, gid, parsed.mod_id)?;
        Ok(ModPage { game: game_id, domain: parsed.domain, mod_info, files })
    }

    /// Downloads (and by default installs) a mod from Nexus Mods, with
    /// `file_id` or the mod's newest main file.
    pub fn nexus_download(
        &self,
        game_id: &str,
        mod_id: u64,
        file_id: Option<u64>,
        install: bool,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Downloaded> {
        let game = self.game(game_id)?;
        let domain = nexus_domain(&game)?;
        let gid = gql::game_id(&domain)?;
        let mod_info = gql::mod_info(&domain, gid, mod_id)?;
        let files = gql::files(&domain, gid, mod_id)?;
        let file = select_file(&files, file_id)?;
        let (uri, via) = self.resolve_uri(&domain, mod_id, file)?;
        save_download(&game, &domain, mod_id, Some(&mod_info), file, &uri, via, install, progress)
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
        if url.trim().get(..6).is_some_and(|p| p.eq_ignore_ascii_case("nxm://")) {
            return self.handle_nxm(url, install, progress);
        }
        let parsed = NexusModUrl::parse(url)?;
        let game = self.game_for_domain(&parsed.domain)?;
        let gid = gql::game_id(&parsed.domain)?;
        let mod_info = gql::mod_info(&parsed.domain, gid, parsed.mod_id)?;
        let files = gql::files(&parsed.domain, gid, parsed.mod_id)?;
        let file = select_file(&files, file_id.or(parsed.file_id))?;
        let (uri, via) = self.resolve_uri(&parsed.domain, parsed.mod_id, file)?;
        save_download(&game, &parsed.domain, parsed.mod_id, Some(&mod_info), file, &uri, via, install, progress)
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
        save_download(
            &game,
            &link.domain,
            link.mod_id,
            mod_info.as_ref(),
            &file,
            &uri,
            "nxm".into(),
            install,
            progress,
        )
    }

    /// Resolves where to download `file` from, trying the API key first
    /// (Premium) and the captured session otherwise (free).
    fn resolve_uri(&self, domain: &str, mod_id: u64, file: &ModFile) -> Result<(String, String)> {        let key = self.nexus_key();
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

/// Streams `uri` into the game's `downloads/` and installs it, setting Nexus
/// metadata so `loom mods` and the desktop app show the source.
#[allow(clippy::too_many_arguments)]
fn save_download(
    game: &Game,
    domain: &str,
    mod_id: u64,
    mod_info: Option<&ModSummary>,
    file: &ModFile,
    uri: &str,
    via: String,
    install: bool,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Downloaded> {
    let archive = game.downloads_dir().join(safe_file_name(&file.file_name));
    download(uri, &archive, progress)?;
    let installed = if install {
        let opts = InstallOptions {
            name: mod_info.map(|m| m.name.clone()).filter(|n| crate::paths::is_safe_name(n)),
            replace: true,
            meta: ModMeta {
                version: file.version.clone().or_else(|| mod_info.and_then(|m| m.version.clone())),
                nexus: Some(NexusRef { game: domain.to_owned(), mod_id, file_id: Some(file.file_id) }),
                ..ModMeta::default()
            },
        };
        Some(game.install_mod(&archive, &opts)?)
    } else {
        None
    };
    Ok(Downloaded {
        game: game.id().to_owned(),
        archive,
        // The placeholder for a bare nxm link has no category; real listing
        // entries always have one.
        file: (!file.category.is_empty()).then(|| file.clone()),
        mod_info: mod_info.cloned(),
        via,
        installed,
    })
}

/// The game's Nexus domain, or an explanation of why there is none.
fn nexus_domain(game: &Game) -> Result<String> {
    game.spec()
        .nexus_domain
        .clone()
        .ok_or_else(|| Error::invalid(format!("{} does not use Nexus Mods (its plugin has no nexus_domain)", game.id())))
}

/// The file to download: `file_id`, else the newest `MAIN` file, else the
/// newest file that is not archived or removed.
fn select_file(files: &[ModFile], file_id: Option<u64>) -> Result<&ModFile> {
    if let Some(id) = file_id {
        return files
            .iter()
            .find(|f| f.file_id == id)
            .ok_or_else(|| Error::invalid(format!("the mod has no file {id}; list its files first")));
    }
    let newest = |keep: &dyn Fn(&ModFile) -> bool| files.iter().filter(|f| keep(f)).max_by_key(|f| f.uploaded);
    newest(&|f| f.category == "MAIN")
        .or_else(|| newest(&|f| !matches!(f.category.as_str(), "OLD_VERSION" | "ARCHIVED" | "REMOVED")))
        .or_else(|| newest(&|_| true))
        .ok_or_else(|| Error::invalid("the mod has no files to download"))
}

fn safe_file_name(name: &str) -> String {
    let n: String = name.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect();
    if n.trim().is_empty() { "download.bin".into() } else { n }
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
        let files = vec![
            file(1, "MAIN", 100),
            file(2, "MAIN", 300),
            file(3, "OPTIONAL", 400),
            file(4, "ARCHIVED", 500),
        ];
        assert_eq!(select_file(&files, None).unwrap().file_id, 2);
        assert_eq!(select_file(&files, Some(4)).unwrap().file_id, 4);
        assert!(select_file(&files, Some(9)).is_err());
    }

    #[test]
    fn falls_back_when_no_main_file() {
        let files = vec![file(1, "ARCHIVED", 100), file(2, "OPTIONAL", 50), file(3, "OLD_VERSION", 200)];
        assert_eq!(select_file(&files, None).unwrap().file_id, 2);
        let only_old = vec![file(1, "ARCHIVED", 100), file(2, "OLD_VERSION", 200)];
        assert_eq!(select_file(&only_old, None).unwrap().file_id, 2);
    }

    #[test]
    fn parses_content_range() {
        assert_eq!(content_range_total("bytes 100-199/1000"), Some(1000));
        assert_eq!(content_range_total("bytes */1000"), Some(1000));
        assert_eq!(content_range_total("bytes 0-1/*"), None);
    }

    #[test]
    fn keeps_file_names_safe() {
        assert_eq!(safe_file_name("SkyUI-12604-6-11.zip"), "SkyUI-12604-6-11.zip");
        assert_eq!(safe_file_name("a/b:c.zip"), "a_b_c.zip");
        assert_eq!(safe_file_name("  "), "download.bin");
    }

    #[test]
    fn parses_mod_urls() {
        let u = NexusModUrl::parse("https://www.nexusmods.com/skyrimspecialedition/mods/12604").unwrap();
        assert_eq!(u.domain, "skyrimspecialedition");
        assert_eq!(u.mod_id, 12604);
        assert_eq!(u.file_id, None);

        let u2 = NexusModUrl::parse("https://nexusmods.com/SkyrimSpecialEdition/mods/12604?tab=files&file_id=749043#content").unwrap();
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
}
