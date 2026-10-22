//! Anonymous GraphQL v2 client (`api.nexusmods.com/v2/graphql`).
//!
//! Mod search, mod info and file lists need no credentials and no browser:
//! the `api` host is not Cloudflare-gated. Query shapes mirror the ones the
//! site sends (see the nexusmods-frontend-api wiki: "05 — Search" and
//! "03 — GraphQL: Mods").

use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::{Error, Result};

const ENDPOINT: &str = "https://api.nexusmods.com/v2/graphql";
const UA: &str = concat!("Loom/", env!("CARGO_PKG_VERSION"), " (+https://github.com/enrell/loom)");

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        ureq::Agent::new_with_config(config)
    })
}

fn post(query: &str, variables: &Value) -> Result<Value> {
    let body = serde_json::to_vec(&json!({ "query": query, "variables": variables })).expect("JSON");
    let mut resp = agent()
        .post(ENDPOINT)
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .header("user-agent", UA)
        .send(body.as_slice())
        .map_err(|e| Error::Network(format!("Nexus GraphQL: {e}")))?;
    let status = resp.status().as_u16();
    let mut text = String::new();
    resp.body_mut().as_reader().read_to_string(&mut text).map_err(|e| Error::Network(format!("Nexus GraphQL: {e}")))?;
    let v: Value = serde_json::from_str(&text)
        .map_err(|_| Error::Network(format!("Nexus GraphQL: unreadable reply (HTTP {status})")))?;
    if let Some(msg) = v.pointer("/errors/0/message").and_then(Value::as_str) {
        return Err(Error::Network(format!("Nexus GraphQL: {msg}")));
    }
    if !(200..300).contains(&status) {
        return Err(Error::Network(format!("Nexus GraphQL: HTTP {status}")));
    }
    Ok(v)
}

/// The numeric game id GraphQL wants, from a game domain
/// (`skyrimspecialedition` → 1704). Only full domains are answered.
pub fn game_id(domain: &str) -> Result<u64> {
    let v = post("query($domain: String!) { game(domainName: $domain) { id } }", &json!({ "domain": domain }))?;
    v.pointer("/data/game/id")
        .and_then(Value::as_u64)
        .ok_or_else(|| Error::invalid(format!("Nexus Mods has no game with the domain {domain:?}")))
}

/// One mod in a search result or lookup.
#[derive(Debug, Clone, Serialize)]
pub struct ModSummary {
    pub mod_id: u64,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub endorsements: u64,
    #[serde(default)]
    pub adult: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Small preview image.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
    /// Full-size main image.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    /// The mod's page on nexusmods.com.
    pub url: String,
}

/// Another mod (or external resource) required by a mod.
#[derive(Debug, Clone, Serialize)]
pub struct ModRequirement {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mod_id: Option<u64>,
    pub name: String,
    pub external: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// A DLC / expansion required by a mod.
#[derive(Debug, Clone, Serialize)]
pub struct DlcRequirement {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// Full structured details of a mod: summary, README/description, tags and
/// requirements.
#[derive(Debug, Clone, Serialize)]
pub struct ModDetails {
    #[serde(flatten)]
    pub summary: ModSummary,
    /// Full mod README / description (BBCode / HTML from the mod page).
    pub description: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requirements: Vec<ModRequirement>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dlc_requirements: Vec<DlcRequirement>,
}

#[derive(Deserialize)]
struct Node {
    #[serde(rename = "modId")]
    mod_id: u64,
    name: String,
    version: Option<String>,
    author: Option<String>,
    summary: Option<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    endorsements: u64,
    #[serde(rename = "adultContent", default)]
    adult: bool,
    #[serde(rename = "updatedAt")]
    updated_at: Option<String>,
    #[serde(rename = "modCategory")]
    category: Option<Category>,
    #[serde(rename = "thumbnailLargeUrl")]
    thumbnail: Option<String>,
    #[serde(rename = "pictureUrl")]
    picture: Option<String>,
}

#[derive(Deserialize)]
struct Category {
    name: Option<String>,
}

impl Node {
    fn into_summary(self, domain: &str) -> ModSummary {
        ModSummary {
            url: format!("https://www.nexusmods.com/{domain}/mods/{}", self.mod_id),
            mod_id: self.mod_id,
            name: self.name,
            version: self.version.filter(|v| !v.is_empty()),
            author: self.author,
            summary: self.summary,
            downloads: self.downloads,
            endorsements: self.endorsements,
            adult: self.adult,
            updated_at: self.updated_at,
            category: self.category.and_then(|c| c.name),
            thumbnail: self.thumbnail.filter(|u| !u.is_empty()),
            picture: self.picture.filter(|u| !u.is_empty()),
        }
    }
}

/// A mod's files as the site's Files tab lists them.
#[derive(Debug, Clone, Serialize)]
pub struct ModFile {
    pub file_id: u64,
    /// Opaque id used in `www.nexusmods.com/api/files/{uid}/download`.
    pub uid: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// `MAIN`, `UPDATE`, `OPTIONAL`, `OLD_VERSION`, `MISCELLANEOUS`, `REMOVED`, `ARCHIVED`.
    pub category: String,
    /// The archive's file name (`SkyUI-12604-6-11-1778020881.zip`).
    pub file_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Unix seconds.
    #[serde(default)]
    pub uploaded: u64,
    #[serde(default)]
    pub downloads: u64,
    pub primary: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Deserialize)]
struct FileNode {
    #[serde(rename = "fileId")]
    file_id: u64,
    uid: String,
    name: String,
    version: Option<String>,
    category: String,
    #[serde(rename = "uri")]
    file_name: String,
    #[serde(rename = "sizeInBytes")]
    size: Option<BigInt>,
    #[serde(default)]
    date: u64,
    #[serde(rename = "totalDownloads", default)]
    downloads: u64,
    /// 1 for the primary file.
    #[serde(default)]
    primary: i64,
    description: Option<String>,
}

impl FileNode {
    fn into_file(self) -> ModFile {
        ModFile {
            file_id: self.file_id,
            uid: self.uid,
            name: self.name,
            version: self.version.filter(|v| !v.is_empty()),
            category: self.category,
            file_name: self.file_name,
            size: self.size.map(BigInt::into_u64),
            uploaded: self.date,
            downloads: self.downloads,
            primary: self.primary == 1,
            description: self.description,
        }
    }
}

/// GraphQL's `BigInt` arrives as a number or a string.
#[derive(Deserialize)]
#[serde(untagged)]
enum BigInt {
    Number(u64),
    Text(String),
}

impl BigInt {
    fn into_u64(self) -> u64 {
        match self {
            BigInt::Number(n) => n,
            BigInt::Text(s) => s.parse().unwrap_or(0),
        }
    }
}

const MOD_FIELDS: &str = "modId name version author summary downloads endorsements adultContent updatedAt modCategory { name } thumbnailLargeUrl pictureUrl";

/// Searches a game's mods by name (`""` = every mod), best-endorsed first.
/// Returns `(total matches, page of results)`.
pub fn search(domain: &str, query: &str, count: usize) -> Result<(u64, Vec<ModSummary>)> {
    let mut filter = json!({ "gameDomainName": [{ "value": domain }] });
    if !query.trim().is_empty() {
        filter["name"] = json!([{ "value": query.trim(), "op": "WILDCARD" }]);
    }
    let v = post(
        &format!(
            "query($filter: ModsFilter, $sort: [ModsSort!], $count: Int) {{
               list: mods(filter: $filter, sort: $sort, count: $count) {{ totalCount nodes {{ {MOD_FIELDS} }} }}
             }}"
        ),
        &json!({ "filter": filter, "sort": [{ "endorsements": { "direction": "DESC" } }], "count": count }),
    )?;
    let total = v.pointer("/data/list/totalCount").and_then(Value::as_u64).unwrap_or(0);
    let nodes: Vec<Node> = serde_json::from_value(v.pointer("/data/list/nodes").cloned().unwrap_or_default())
        .map_err(|e| Error::Network(format!("Nexus search: {e}")))?;
    Ok((total, nodes.into_iter().map(|n| n.into_summary(domain)).collect()))
}

/// One mod by id (name, version, author, …).
pub fn mod_info(domain: &str, game_id: u64, mod_id: u64) -> Result<ModSummary> {
    let v = post(
        &format!("query($modId: ID!, $gameId: ID!) {{ mod(modId: $modId, gameId: $gameId) {{ {MOD_FIELDS} }} }}"),
        &json!({ "modId": mod_id.to_string(), "gameId": game_id.to_string() }),
    )?;
    let node: Node = serde_json::from_value(v.pointer("/data/mod").cloned().unwrap_or_default())
        .map_err(|_| Error::invalid(format!("Nexus Mods has no mod {mod_id} in {domain}")))?;
    Ok(node.into_summary(domain))
}

#[derive(Deserialize)]
struct DetailsNode {
    #[serde(flatten)]
    base: Node,
    #[serde(default)]
    description: String,
    #[serde(default)]
    tags: Vec<TagNode>,
    #[serde(rename = "modRequirements")]
    requirements: Option<RequirementsNode>,
}

#[derive(Deserialize)]
struct TagNode {
    name: String,
}

#[derive(Deserialize)]
struct RequirementsNode {
    #[serde(rename = "dlcRequirements", default)]
    dlc: Vec<DlcNode>,
    #[serde(rename = "nexusRequirements")]
    nexus: Option<ReqPageNode>,
}

#[derive(Deserialize)]
struct DlcNode {
    #[serde(rename = "gameExpansion")]
    expansion: ExpansionNode,
    notes: Option<String>,
}

#[derive(Deserialize)]
struct ExpansionNode {
    id: BigInt,
    name: String,
}

#[derive(Deserialize)]
struct ReqPageNode {
    #[serde(default)]
    nodes: Vec<ReqNode>,
}

#[derive(Deserialize)]
struct ReqNode {
    #[serde(rename = "modId")]
    mod_id: Option<BigInt>,
    #[serde(rename = "modName")]
    name: String,
    #[serde(rename = "externalRequirement", default)]
    external: bool,
    url: Option<String>,
    notes: Option<String>,
}

/// Full mod details by id: summary, README (`description`), tags and requirements.
pub fn mod_details(domain: &str, game_id: u64, mod_id: u64) -> Result<ModDetails> {
    let v = post(
        &format!(
            "query($modId: ID!, $gameId: ID!) {{
               mod(modId: $modId, gameId: $gameId) {{
                 {MOD_FIELDS}
                 description
                 tags {{ name }}
                 modRequirements {{
                   dlcRequirements {{ gameExpansion {{ id name }} notes }}
                   nexusRequirements(offset: 0, count: 100) {{
                     nodes {{ modId modName externalRequirement url notes }}
                   }}
                 }}
               }}
             }}"
        ),
        &json!({ "modId": mod_id.to_string(), "gameId": game_id.to_string() }),
    )?;
    let node: DetailsNode = serde_json::from_value(v.pointer("/data/mod").cloned().unwrap_or_default())
        .map_err(|_| Error::invalid(format!("Nexus Mods has no mod {mod_id} in {domain}")))?;
    let summary = node.base.into_summary(domain);
    let tags = node.tags.into_iter().map(|t| t.name).filter(|s| !s.is_empty()).collect();
    let (requirements, dlc_requirements) = split_requirements(domain, node.requirements);
    Ok(ModDetails { summary, description: node.description, tags, requirements, dlc_requirements })
}

/// Requirements only, without the mod's README. A download warns from this:
/// the description is large and the requirement list is what the caller needs.
pub fn requirements(domain: &str, game_id: u64, mod_id: u64) -> Result<(Vec<ModRequirement>, Vec<DlcRequirement>)> {
    let v = post(
        "query($modId: ID!, $gameId: ID!) {
           mod(modId: $modId, gameId: $gameId) {
             modRequirements {
               dlcRequirements { gameExpansion { id name } notes }
               nexusRequirements(offset: 0, count: 100) {
                 nodes { modId modName externalRequirement url notes }
               }
             }
           }
         }",
        &json!({ "modId": mod_id.to_string(), "gameId": game_id.to_string() }),
    )?;
    let page = v.pointer("/data/mod").cloned().unwrap_or(Value::Null);
    if page.is_null() {
        return Err(Error::invalid(format!("Nexus Mods has no mod {mod_id} in {domain}")));
    }
    let reqs = match page.get("modRequirements") {
        Some(Value::Null) | None => None,
        Some(v) => {
            Some(serde_json::from_value(v.clone()).map_err(|e| Error::Network(format!("Nexus requirements: {e}")))?)
        }
    };
    Ok(split_requirements(domain, reqs))
}

fn split_requirements(domain: &str, reqs: Option<RequirementsNode>) -> (Vec<ModRequirement>, Vec<DlcRequirement>) {
    let mut requirements = Vec::new();
    let mut dlc_requirements = Vec::new();
    let Some(reqs) = reqs else { return (requirements, dlc_requirements) };
    for d in reqs.dlc {
        dlc_requirements.push(DlcRequirement {
            id: d.expansion.id.into_u64().to_string(),
            name: d.expansion.name,
            notes: d.notes.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()),
        });
    }
    if let Some(page) = reqs.nexus {
        for r in page.nodes {
            let mid = r.mod_id.map(BigInt::into_u64).filter(|id| *id > 0);
            let url = r.url.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).or_else(|| {
                (!r.external).then(|| mid.map(|id| format!("https://www.nexusmods.com/{domain}/mods/{id}"))).flatten()
            });
            requirements.push(ModRequirement {
                mod_id: mid,
                name: r.name,
                external: r.external,
                url,
                notes: r.notes.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()),
            });
        }
    }
    (requirements, dlc_requirements)
}

/// A mod's file list, newest uploads last (as the API returns them).
pub fn files(domain: &str, game_id: u64, mod_id: u64) -> Result<Vec<ModFile>> {
    let v = post(
        "query($modId: ID!, $gameId: ID!) {
           modFiles(modId: $modId, gameId: $gameId) {
             fileId uid name version category uri description sizeInBytes date totalDownloads primary
           }
         }",
        &json!({ "modId": mod_id.to_string(), "gameId": game_id.to_string() }),
    )?;
    let nodes: Vec<FileNode> = serde_json::from_value(v.pointer("/data/modFiles").cloned().unwrap_or_default())
        .map_err(|e| Error::Network(format!("Nexus files: {e}")))?;
    if nodes.is_empty() {
        return Err(Error::invalid(format!("Nexus mod {mod_id} in {domain} has no files")));
    }
    Ok(nodes.into_iter().map(FileNode::into_file).collect())
}
