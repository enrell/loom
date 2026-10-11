// wreq probe: replay browser cookies with Chrome TLS fingerprint emulation.
// Reads ../cf.env (COOKIE=..., UA=...) — never committed.
use std::fs;

#[tokio::main]
async fn main() {
    let env = fs::read_to_string("cf.env").expect("cf.env missing");
    let mut cookie = String::new();
    let mut ua = String::new();
    for line in env.lines() {
        if let Some(v) = line.strip_prefix("COOKIE=") { cookie = v.into(); }
        if let Some(v) = line.strip_prefix("UA=") { ua = v.into(); }
    }

    let client = wreq::Client::builder()
        .emulation(wreq_util::Emulation::Chrome146)
        .redirect(wreq::redirect::Policy::none())
        .build()
        .expect("client");
    // ^ if Emulation isn't in wreq_util, alternative: wreq::Emulation::builder() + manual opts

    for url in [
        "https://www.nexusmods.com/skyrimspecialedition/mods/12604",
        "https://www.nexusmods.com/api/files/7318625021427/download",
        "https://www.nexusmods.com/api/files/7318625021427/download?nmm=1",
        "https://next.nexusmods.com/api/graphql",
    ] {
        let req = client.get(url)
            .header("user-agent", &ua)
            .header("cookie", &cookie);
        let req = if url.contains("graphql") {
            req.header("content-type", "application/json")
        } else { req };
        match req.send().await {
            Ok(r) => {
                let loc = r.headers().get("location").and_then(|h| h.to_str().ok()).map(|s| s.to_string());
                println!("{} -> {} | loc: {:?} | server: {:?}",
                    url, r.status(), loc, r.headers().get("server"));
                let body = r.text().await.unwrap_or_default();
                println!("    body[0..120]: {}", &body[..body.len().min(120)].replace('\n', " "));

                // Follow the 302 manually and hunt the signed CDN url in the HTML.
                if let Some(loc) = loc {
                    if loc.contains("nexusmods.com") {
                        let p2 = client.get(loc).header("user-agent", &ua).header("cookie", &cookie);
                        if let Ok(r2) = p2.send().await {
                            let html = r2.text().await.unwrap_or_default();
                            for marker in ["download-url", "mod-file-download", "filedelivery", "supporter", "cdn.nexusmods"] {
                                if let Some(i) = html.find(marker) {
                                    println!("    FOUND '{marker}' @{}: ...{}", i,
                                        &html[i..(i + 260).min(html.len())].replace('\n', " "));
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
