//! `<library>/config.toml`: user settings.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Context, Error, Result};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Personal Nexus Mods API key (nexusmods.com → Site preferences → API).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nexus_api_key: Option<String>,
    /// Nexus Mods session cookies, as one `Cookie:` header value (advanced;
    /// lets free accounts download without the API). Captured in Settings →
    /// Nexus Mods from the built-in Nexus browser.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nexus_cookies: Option<String>,
    /// The user agent that issued [`Config::nexus_cookies`]. Cloudflare ties
    /// `cf_clearance` to it, so the pair must be replayed together.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nexus_user_agent: Option<String>,
    /// Folder holding `openvfs-inject.exe` and `openvfs_hook.dll` (hook mode).
    /// Defaults to the folder of the running executable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openvfs_dir: Option<PathBuf>,
    /// Extra folders searched for tools (xTranslator, xEdit, …).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tool_paths: Vec<PathBuf>,
    /// Folders holding scene catalogs (`<game id>.json`, see docs/SCENES.md),
    /// searched in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub catalog_dirs: Vec<PathBuf>,
    /// Marketplace import path; defaults to [`crate::marketplace::DEFAULT`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marketplace: Option<String>,
    /// How games are started: `auto` (mount when WinFsp is installed, else
    /// hook), `mount` or `hook`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_mode: Option<String>,
    /// The desktop app already offered the AI-agent setup wizard.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub agents_wizard_seen: bool,
    /// Show adult mod images without the blur. Off until the user turns it on.
    /// The desktop offers the switch only while a Nexus account is signed in.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub show_adult_images: bool,
    /// Keep each archive in the downloads folder after its mod is installed. Off (the default), an archive
    /// downloaded from Nexus Mods is deleted once installed: the game uses the installed mod, and the archive
    /// is downloaded again if the mod is reinstalled. An archive whose FOMOD answers were guessed stays until
    /// the mod is reinstalled with answers.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub keep_downloads: bool,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|e| Error::BadFile { path: path.into(), message: e.to_string() }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(Error::Io { context: format!("reading {}", path.display()), source: e }),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self).expect("config serializes");
        crate::fsx::write_atomic(path, text.as_bytes()).ctx(|| format!("writing {}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adult_images_stay_off_until_asked() {
        let fresh: Config = toml::from_str("").unwrap();
        assert!(!fresh.show_adult_images);
        let on: Config = toml::from_str("show_adult_images = true\n").unwrap();
        assert!(on.show_adult_images);
        let text = toml::to_string(&Config { show_adult_images: true, ..Config::default() }).unwrap();
        assert!(text.contains("show_adult_images = true"));
        assert!(!toml::to_string(&Config::default()).unwrap().contains("show_adult_images"));
    }
}
