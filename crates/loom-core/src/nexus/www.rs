//! The Cloudflare-gated `www.nexusmods.com` hop: `?nmm=1` → signed `nxm://`.
//!
//! Plain HTTP clients get 403 here — Cloudflare checks the TLS fingerprint
//! (JA3/JA4), not just cookies. wreq replays the user's session with Chrome's
//! fingerprint, which the site accepts; the user agent must be the one the
//! cookies were issued to (`cf_clearance` is bound to it). See the
//! nexusmods-frontend-api repo: "06 — Fluxo de download".

use crate::error::{Error, Result};

/// Browser state captured from a signed-in browser session.
pub struct Session {
    /// One `Cookie:` header value (`cf_clearance=…; nexusmods_session=…; …`).
    pub cookies: String,
    pub user_agent: String,
}

/// Asks the site for `files/{uid}/download?nmm=1`, follows the redirect to the
/// mod page and returns the URL it renders: usually a signed `nxm://` link
/// (exchange it through the v1 API), sometimes a direct CDN URL. Both are
/// returned as-is.
pub fn resolve(session: &Session, uid: &str, file_id: u64) -> Result<String> {
    let url = format!("https://www.nexusmods.com/api/files/{uid}/download?nmm=1");
    let html = block_on(fetch(session, &url))?;
    let rendered = rendered_download(&html);
    let url = rendered
        .iter()
        .find(|(id, _)| *id == Some(file_id))
        .or_else(|| rendered.first())
        .map(|(_, url)| url.trim().to_owned())
        .filter(|u| !u.is_empty() && !u.starts_with('#'))
        .ok_or_else(|| {
            Error::Network(format!(
                "Nexus Mods rendered no download link for file {file_id} — the session is probably \
                 expired: sign in to Nexus Mods in the built-in browser and capture the session \
                 again in Settings (or use an API key)"
            ))
        })?;
    Ok(url)
}

/// Cheap liveness check: does this session still pass Cloudflare on `www`?
/// A valid `cf_clearance` bound to the user agent answers 200; a stale one
/// gets the challenge page instead. Used to keep sessions warm.
pub fn probe(session: &Session) -> bool {
    block_on(async {
        let Ok(client) = wreq::Client::builder()
            .emulation(emulation(&session.user_agent))
            .redirect(wreq::redirect::Policy::none())
            .build()
        else {
            return false;
        };
        let Ok(resp) = client
            .get("https://www.nexusmods.com/games")
            .header("user-agent", &session.user_agent)
            .header("cookie", &session.cookies)
            .send()
            .await
        else {
            return false;
        };
        resp.status().is_success()
    })
}

async fn fetch(session: &Session, url: &str) -> Result<String> {
    let client = wreq::Client::builder()
        .emulation(emulation(&session.user_agent))
        .redirect(wreq::redirect::Policy::none())
        .build()
        .map_err(|e| Error::Network(format!("Nexus browser: {e}")))?;
    let mut url = url.to_owned();
    for _ in 0..6 {
        let resp = client
            .get(&url)
            .header("user-agent", &session.user_agent)
            .header("cookie", &session.cookies)
            .send()
            .await
            .map_err(|e| Error::Network(format!("Nexus browser: {e}")))?;
        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            let loc = resp.headers().get("location").and_then(|v| v.to_str().ok()).map(str::to_owned);
            let Some(loc) = loc else {
                return Err(Error::Network(format!("www.nexusmods.com redirected (HTTP {status}) without a location")));
            };
            url = absolute(&url, &loc);
            continue;
        }
        if status == 403 {
            return Err(Error::Network(
                "Nexus Mods refused the request (Cloudflare HTTP 403): the saved cookies and user \
                 agent are stale or from different browsers — sign in to Nexus Mods in the built-in \
                 browser and capture the session again in Settings"
                    .into(),
            ));
        }
        if !(200..300).contains(&status) {
            return Err(Error::Network(format!("www.nexusmods.com returned HTTP {status} while resolving a download")));
        }
        return resp.text().await.map_err(|e| Error::Network(format!("Nexus browser: {e}")));
    }
    Err(Error::Network("www.nexusmods.com redirected in a loop while resolving the download".into()))
}

/// Picks the TLS/HTTP2 profile matching the user agent the cookies were issued
/// to: Cloudflare ties `cf_clearance` to the UA and cross-checks header
/// coherence (`sec-ch-ua` etc.), so replaying a Chrome 146 session through a
/// newer emulation gets the request blocked.
fn emulation(user_agent: &str) -> wreq_util::Emulation {
    use wreq_util::Platform;

    let platform = if user_agent.contains("Windows") {
        Platform::Windows
    } else if user_agent.contains("Macintosh") || user_agent.contains("Mac OS X") {
        Platform::MacOS
    } else if user_agent.contains("Android") {
        Platform::Android
    } else if user_agent.contains("iPhone") || user_agent.contains("iPad") {
        Platform::IOS
    } else if user_agent.contains("Linux") {
        Platform::Linux
    } else {
        Platform::Windows
    };

    wreq_util::Emulation::builder().profile(chrome_profile(user_agent)).platform(platform).build()
}

/// The `Chrome<major>` profile for the UA's Chrome version, the newest profile
/// not above it, or the newest Chrome profile when the UA names no Chrome.
fn chrome_profile(user_agent: &str) -> wreq_util::Profile {
    use wreq_util::Profile;

    let major = user_agent
        .split_once("Chrome/")
        .and_then(|(_, rest)| rest.split('.').next())
        .and_then(|v| v.parse::<u32>().ok());
    let version = |p: &Profile| format!("{p:?}").strip_prefix("Chrome").and_then(|n| n.parse::<u32>().ok());
    let Some(major) = major else {
        return Profile::VARIANTS.iter().rev().find(|p| version(p).is_some()).copied().unwrap_or_default();
    };
    if let Some(exact) = Profile::VARIANTS.iter().find(|p| version(p) == Some(major)) {
        return *exact;
    }
    Profile::VARIANTS
        .iter()
        .filter_map(|p| version(p).filter(|v| *v <= major).map(|v| (v, p)))
        .max_by_key(|(v, _)| *v)
        .map(|(_, p)| *p)
        .unwrap_or_default()
}

/// `location` relative to `base` (the site answers with absolute paths).
fn absolute(base: &str, location: &str) -> String {
    if location.starts_with("http://") || location.starts_with("https://") {
        return location.to_owned();
    }
    if let Some(rest) = location.strip_prefix("//") {
        return format!("https://{rest}");
    }
    let host = base.split('/').take(3).collect::<Vec<_>>().join("/");
    format!("{host}{}", if location.starts_with('/') { location.to_owned() } else { format!("/{location}") })
}

/// Runs a future on a fresh current-thread runtime on its own thread, so this
/// works from plain sync code and from inside the desktop app's async runtime
/// alike (`block_on` cannot nest).
fn block_on<F>(future: F) -> F::Output
where
    F: std::future::Future + Send,
    F::Output: Send,
{
    std::thread::scope(|scope| {
        scope
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
                rt.block_on(future)
            })
            .join()
            .expect("network worker panicked")
    })
}

/// `(file-id, download-url)` for every `<mod-file-download>` element.
fn rendered_download(html: &str) -> Vec<(Option<u64>, String)> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("<mod-file-download") {
        rest = &rest[i..];
        let end = rest.find('>').map_or(rest.len(), |e| e + 1);
        let tag = &rest[..end];
        if let Some(url) = attr(tag, "download-url") {
            out.push((attr(tag, "file-id").and_then(|v| v.parse().ok()), unescape(&url)));
        }
        rest = &rest[end..];
    }
    out
}

/// The value of `name="…"` (or `name='…'`, or unquoted) in an HTML tag.
fn attr(tag: &str, name: &str) -> Option<String> {
    let mut search = tag;
    while let Some(at) = search.find(name) {
        let starts_word = at == 0 || search[..at].ends_with(|c: char| c.is_ascii_whitespace());
        let after = search[at + name.len()..].trim_start();
        if starts_word && let Some(after) = after.strip_prefix('=') {
            let after = after.trim_start();
            let quote = after.chars().next()?;
            if quote == '"' || quote == '\'' {
                return after[1..].split_once(quote).map(|(v, _)| v.to_owned());
            }
            return Some(after.split_whitespace().next().unwrap_or_default().to_owned());
        }
        search = &search[at + name.len()..];
    }
    None
}

fn unescape(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"
        <mod-download-modal file="{&quot;name&quot;:&quot;SkyUI&quot;}"></mod-download-modal>
        <mod-file-download file-id="749043" game-id="1704" filesize-bytes="2693003"
            download-url="nxm://skyrimspecialedition/mods/12604/files/749043?key=abc&amp;expires=1700000000&amp;user_id=42">
        </mod-file-download>"#;

    #[test]
    fn finds_the_nxm_link() {
        let urls = rendered_download(PAGE);
        assert_eq!(urls.len(), 1);
        assert_eq!(urls[0].0, Some(749_043));
        assert_eq!(
            urls[0].1,
            "nxm://skyrimspecialedition/mods/12604/files/749043?key=abc&expires=1700000000&user_id=42"
        );
    }

    #[test]
    fn raw_ampersands_and_single_quotes() {
        let html =
            "<mod-file-download file-id='1' download-url='nxm://g/mods/1/files/1?key=k&expires=7'></mod-file-download>";
        let urls = rendered_download(html);
        assert_eq!(urls[0].1, "nxm://g/mods/1/files/1?key=k&expires=7");
    }

    #[test]
    fn empty_and_error_links_are_filtered_by_resolve() {
        let empty = r#"<mod-file-download file-id="1" download-url=""></mod-file-download>"#;
        assert!(rendered_download(empty).iter().all(|(_, url)| url.is_empty()));
        let err = r##"<mod-file-download file-id="1" download-url="#ERROR-download-location-not-found"></mod-file-download>"##;
        assert!(rendered_download(err).iter().all(|(_, url)| url.starts_with('#')));
    }

    #[test]
    fn picks_the_profile_matching_the_user_agent() {
        use wreq_util::Profile;

        let ua = |version| {
            format!(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                 Chrome/{version} Safari/537.36"
            )
        };
        assert_eq!(chrome_profile(&ua("146.0.0.0")), Profile::Chrome146);
        assert_eq!(chrome_profile(&ua("149.0.7444.62")), Profile::Chrome149);
        // Chrome 102/103 have no profile of their own: use the nearest older.
        assert_eq!(chrome_profile(&ua("102.0.5005.115")), Profile::Chrome101);
        // A version newer than any profile: use the newest one.
        assert_eq!(chrome_profile(&ua("999.0.0.0")), Profile::Chrome149);
        // No Chrome token at all: still pick a Chrome fingerprint over the
        // plain library one, Cloudflare behaves better with it.
        assert_eq!(chrome_profile("Mozilla/5.0 (Macintosh) AppleWebKit/605.1.15"), Profile::Chrome149);
    }

    #[test]
    fn absolute_redirects() {
        assert_eq!(
            absolute("https://www.nexusmods.com/api/files/1/download", "/skyrim/mods/1"),
            "https://www.nexusmods.com/skyrim/mods/1"
        );
        assert_eq!(absolute("https://www.nexusmods.com/x", "//cdn.example/a"), "https://cdn.example/a");
        assert_eq!(absolute("https://www.nexusmods.com/x", "https://other.example/a"), "https://other.example/a");
    }
}
