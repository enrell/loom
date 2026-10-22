//! A Chrome DevTools Protocol client, just enough to drive a real browser from
//! the command line.
//!
//! The browser's debugging endpoint is a plain `ws://` socket on localhost, so
//! this needs no TLS: [`tungstenite`] is pulled in with `default-features =
//! false` for that reason.
//!
//! Everything here is blocking and request/response. CDP also pushes
//! unsolicited events (navigation, console, network), so [`Cdp::send`] reads
//! past anything that does not carry the id it is waiting for.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::{Value, json};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

use crate::error::{Error, Result};

/// The socket `connect` hands back. Plain `ws://` never negotiates TLS, so the
/// stream is never wrapped, but the type allows for it.
type Socket = WebSocket<MaybeTlsStream<std::net::TcpStream>>;

/// A browser page Loom is talking to over the DevTools protocol.
pub struct Cdp {
    sock: Socket,
    next_id: u64,
    /// Events the browser pushed while waiting for a reply. They are the only
    /// way to see *what the page did* without asking it.
    events: Vec<Value>,
    /// What each request was, by id. A response event does not say whether a
    /// request was a GET or a POST, and the difference is the whole point here:
    /// loading the sign-in page and submitting it are both a 200 on the same
    /// URL, and only the second one signs anyone in.
    requests: HashMap<String, (String, String)>,
}

impl Cdp {
    /// Connects to a target's `webSocketDebuggerUrl` (from `/json/list`).
    pub fn connect(url: &str) -> Result<Self> {
        let (sock, _) =
            tungstenite::connect(url).map_err(|e| Error::Network(format!("could not talk to the browser: {e}")))?;
        // The browser dies mid-login often enough that a hung read would leave
        // the command stuck forever.
        if let MaybeTlsStream::Plain(tcp) = sock.get_ref() {
            let _ = tcp.set_read_timeout(Some(std::time::Duration::from_secs(30)));
            let _ = tcp.set_write_timeout(Some(std::time::Duration::from_secs(30)));
        }
        Ok(Self { sock, next_id: 0, events: Vec::new(), requests: HashMap::new() })
    }

    /// Calls a CDP method and returns its result.
    pub fn send<P: Serialize>(&mut self, method: &str, params: P) -> Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        let frame = json!({ "id": id, "method": method, "params": params });
        self.write(&frame.to_string())?;

        // Events arrive interleaved with replies; only ours ends this loop.
        for _ in 0..512 {
            let msg = self.read()?;
            let Some(reply) = msg.as_object() else { continue };
            if reply.get("id").and_then(Value::as_u64) != Some(id) {
                // Not our answer: keep it, the caller may be watching for it.
                if reply.contains_key("method") {
                    self.remember_request(&msg);
                    self.events.push(msg);
                }
                continue;
            }
            if let Some(err) = reply.get("error") {
                let detail = err.get("message").and_then(Value::as_str).unwrap_or("unknown");
                return Err(Error::Network(format!("the browser refused {method}: {detail}")));
            }
            return Ok(reply.get("result").cloned().unwrap_or(Value::Null));
        }
        Err(Error::Network(format!("the browser never answered {method}")))
    }

    /// Takes everything the browser pushed since the last call.
    pub fn take_events(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.events)
    }

    /// The method and url of the request a response belongs to. A response
    /// event alone does not say whether it was a GET or a POST — and that is
    /// the difference between opening the sign-in page and signing in.
    pub fn request_of(&self, response: &Value) -> Option<(String, String)> {
        let id = response.pointer("/params/requestId")?.as_str()?;
        self.requests.get(id).cloned()
    }

    fn remember_request(&mut self, event: &Value) {
        if event.get("method").and_then(Value::as_str) != Some("Network.requestWillBeSent") {
            return;
        }
        let (Some(id), Some(method), Some(url)) = (
            event.pointer("/params/requestId").and_then(Value::as_str),
            event.pointer("/params/request/method").and_then(Value::as_str),
            event.pointer("/params/request/url").and_then(Value::as_str),
        ) else {
            return;
        };
        // A long page load would otherwise keep every request alive forever.
        if self.requests.len() > 512 {
            self.requests.clear();
        }
        self.requests.insert(id.to_owned(), (method.to_owned(), url.to_owned()));
    }

    /// Evaluates JavaScript in the page and returns the value the expression
    /// produced (an object shaped like `{"type": …, "value": …}`).
    pub fn eval(&mut self, expr: &str) -> Result<Value> {
        // The envelope nests the evaluation twice: `result.result.value`. Hand
        // back the inner one so callers just look for `value`.
        let out = self.send(
            "Runtime.evaluate",
            json!({
                "expression": expr,
                "returnByValue": true,
                "awaitPromise": true,
            }),
        )?;
        if let Some(details) = out.get("exceptionDetails") {
            let why = details
                .get("exception")
                .and_then(|e| e.get("description"))
                .or_else(|| details.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("the expression threw");
            return Err(Error::Network(format!("{expr} did not run: {why}")));
        }
        Ok(out.get("result").cloned().unwrap_or(Value::Null))
    }

    /// Every cookie the browser currently holds.
    pub fn cookies(&mut self) -> Result<Vec<Cookie>> {
        let result = self.send("Network.getCookies", json!({}))?;
        Ok(result
            .get("cookies")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(Cookie::from_json).collect())
            .unwrap_or_default())
    }

    /// Stores one cookie for every `nexusmods.com` host. `value` is never
    /// included in an error.
    pub fn set_cookie(&mut self, name: &str, value: &str) -> Result<()> {
        let result = self.send(
            "Network.setCookie",
            json!({
                "name": name,
                "value": value,
                "domain": ".nexusmods.com",
                "path": "/",
                "secure": true,
                "sameSite": "None",
            }),
        )?;
        if result.get("success").and_then(Value::as_bool) != Some(true) {
            return Err(Error::Network(format!("the browser refused to store the {name} cookie")));
        }
        Ok(())
    }

    fn write(&mut self, text: &str) -> Result<()> {
        self.sock
            .send(Message::Text(text.into()))
            .map_err(|e| Error::Network(format!("the browser stopped listening: {e}")))
    }

    fn read(&mut self) -> Result<Value> {
        loop {
            match self.sock.read() {
                Ok(Message::Text(text)) => {
                    return serde_json::from_str(&text)
                        .map_err(|e| Error::Network(format!("the browser sent nonsense: {e}")));
                }
                Ok(Message::Ping(payload)) => {
                    // tungstenite answers pings itself, but be explicit.
                    let _ = self.sock.send(Message::Pong(payload));
                }
                Ok(Message::Close(_)) => {
                    return Err(Error::Network("the browser closed the login window".into()));
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    return Err(Error::Network(
                        "the browser stopped answering (the window may have been closed)".into(),
                    ));
                }
                Err(e) => return Err(Error::Network(format!("the browser stopped listening: {e}"))),
            }
        }
    }
}

/// One cookie as CDP reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// `.nexusmods.com`, `www.nexusmods.com`, … (no leading dot added).
    pub domain: String,
    /// `/` unless the cookie is scoped to a path.
    pub path: String,
}

impl Cookie {
    fn from_json(value: &Value) -> Option<Self> {
        let field = |k: &str| value.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        let name = value.get("name")?.as_str()?.to_owned();
        if name.is_empty() {
            return None;
        }
        Some(Self {
            name,
            value: field("value"),
            domain: field("domain"),
            path: {
                let p = value.get("path").and_then(Value::as_str).unwrap_or("/").to_owned();
                if p.is_empty() { "/".to_owned() } else { p }
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(name: &str, domain: &str, path: &str, value: &str) -> Cookie {
        Cookie { name: name.into(), value: value.into(), domain: domain.into(), path: path.into() }
    }

    #[test]
    fn a_cookie_without_a_path_gets_the_root() {
        let parsed = Cookie::from_json(&json!({
            "name": "cf_clearance", "value": "abc", "domain": ".nexusmods.com"
        }));
        assert_eq!(
            parsed,
            Some(cookie("cf_clearance", ".nexusmods.com", "/", "abc")),
            "an empty path means the whole site"
        );
    }

    #[test]
    fn a_cookie_without_a_name_is_dropped() {
        assert_eq!(Cookie::from_json(&json!({ "value": "abc", "domain": ".x" })), None);
    }
}
