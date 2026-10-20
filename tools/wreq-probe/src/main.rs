// wreq probe: replay browser cookies with a TLS-fingerprint emulation profile.
//
// Reads ./cf.env (COOKIE=..., UA=...) — never committed. CF_EMU selects the
// emulation profile(s), comma-separated (default chrome146). Prints per-URL
// status, redirect location, cf-mitigated header and (after following) the
// marker snippets, with signed download-url values truncated.
//
//   CF_EMU=chrome146,edge148,chrome149 cargo run --release
use std::fs;

fn emulation(name: &str) -> wreq_util::Profile {
    use wreq_util::Emulation as E;
    match name.trim() {
        "chrome139" => E::Chrome139,
        "chrome146" => E::Chrome146,
        "chrome147" => E::Chrome147,
        "chrome148" => E::Chrome148,
        "chrome149" => E::Chrome149,
        "edge139" => E::Edge139,
        "edge146" => E::Edge146,
        "edge147" => E::Edge147,
        "edge148" => E::Edge148,
        other => panic!("unknown CF_EMU profile '{other}' (try chrome146, edge148, …)"),
    }
}

#[tokio::main]
async fn main() {
    let env = fs::read_to_string("cf.env").expect("cf.env missing");
    let mut cookie = String::new();
    let mut ua = String::new();
    for line in env.lines() {
        if let Some(v) = line.strip_prefix("COOKIE=") { cookie = v.into(); }
        if let Some(v) = line.strip_prefix("UA=") { ua = v.into(); }
    }
    let profiles = std::env::var("CF_EMU").unwrap_or_else(|_| "chrome146".into());
    let referer = std::env::var("CF_REFERER").ok();
    let drop: Vec<String> = std::env::var("CF_DROP")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    if !drop.is_empty() {
        cookie = cookie
            .split(';')
            .map(str::trim)
            .filter(|c| !drop.iter().any(|d| c.split('=').next() == Some(d.as_str())))
            .collect::<Vec<_>>()
            .join("; ");
    }
    let urls: Vec<String> = std::env::var("CF_URL")
        .ok()
        .map(|v| v.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_else(|| {
            vec![
                "https://www.nexusmods.com/skyrimspecialedition/mods/12604".into(),
                "https://www.nexusmods.com/api/files/7318625021427/download".into(),
                "https://www.nexusmods.com/api/files/7318625021427/download?nmm=1".into(),
                "https://next.nexusmods.com/api/graphql".into(),
            ]
        });
    let names: Vec<&str> = cookie.split(';').map(|c| c.trim().split('=').next().unwrap_or("")).collect();
    println!("cookie: {} bytes | {} | dropped: {:?}", cookie.len(), names.join(", "), drop);

    for profile in profiles.split(',') {
        let client = wreq::Client::builder()
            .emulation(emulation(profile))
            .redirect(wreq::redirect::Policy::none())
            .build()
            .expect("client");
        println!("=== emulation: {profile} ===");

        for url in &urls {
            let req = client.get(url).header("user-agent", &ua).header("cookie", &cookie);
            let req = if url.contains("graphql") {
                req.header("content-type", "application/json")
            } else { req };
            let req = match &referer {
                Some(r) if url.contains("nexusmods.com/api/") => req.header("referer", r),
                _ => req,
            };
            match req.send().await {
                Ok(r) => {
                    let status = r.status();
                    let version = r.version();
                    let loc = r.headers().get("location").and_then(|h| h.to_str().ok()).map(|s| s.to_string());
                    let mitigated = r.headers().get("cf-mitigated").and_then(|h| h.to_str().ok()).map(str::to_owned);
                    let server = r.headers().get("server").and_then(|h| h.to_str().ok()).map(str::to_owned);
                    println!("{} -> {} | {:?} | loc: {:?} | cf-mitigated: {:?} | server: {:?}",
                        url, status, version,
                        loc.as_deref().map(|s| s.split('?').next().unwrap_or(s)),
                        mitigated, server);
                    let body = r.text().await.unwrap_or_default();
                    let n = if status.as_u16() >= 400 { 600 } else { 120 };
                    println!("    body[0..{n}]: {}", &body[..body.len().min(n)].replace('\n', " "));

                    // Follow the 302 manually and hunt the signed CDN url in the HTML.
                    if let Some(loc) = loc {
                        if loc.contains("nexusmods.com") {
                            let p2 = client.get(&loc).header("user-agent", &ua).header("cookie", &cookie);
                            if let Ok(r2) = p2.send().await {
                                let html = r2.text().await.unwrap_or_default();
                                for marker in ["download-url", "mod-file-download", "filedelivery", "supporter", "cdn.nexusmods", "ERROR-download-location"] {
                                    if let Some(i) = html.find(marker) {
                                        println!("    FOUND '{marker}' @{}: ...{}", i, redacted(&html[i..(i + 260).min(html.len())]));
                                    }
                                }
                                println!("    page len: {}", html.len());
                            }
                        }
                    }
                }
                Err(e) => println!("{url} -> ERR {e}"),
            }
        }
    }
}

/// One-line snippet with any `download-url="…"` value truncated to its first
/// 48 bytes (the signed CDN urls must not land in logs).
fn redacted(snippet: &str) -> String {
    let s = snippet.replace('\n', " ");
    if let Some(at) = s.find("download-url=\"") {
        let start = at + "download-url=\"".len();
        if let Some(end) = s[start..].find('"') {
            let mut out = s[..start].to_string();
            out.push_str(&s[start..start + end.min(48)]);
            out.push('…');
            return out;
        }
    }
    s
}
