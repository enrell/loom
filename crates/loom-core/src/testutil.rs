//! A throwaway library with one Skyrim-like game, for tests of whole
//! operations (installing, the doctor…) without a real game.

use std::path::PathBuf;

use crate::library::{Game, Loom};

const PLUGIN: &str = r#"
[plugin]
id = "github.com/example/loom-testgame"
name = "Test Game"
version = "0.1.0"
kind = "game"

[game]
id = "testgame"
name = "The Elder Scrolls V: Skyrim Special Edition"
executables = [
  { id = "game", name = "Game", path = "SkyrimSE.exe", default = true },
  { id = "skse", name = "SKSE", path = "skse64_loader.exe", optional = true },
]
logs = ["{game}/logs/*.log"]

[game.detect]
folder_names = ["Test Game"]
requires = ["SkyrimSE.exe", "Data"]

[game.mods]
data_dir = "Data"
data_markers = ["*.esp", "*.esm", "*.esl", "meshes", "textures", "scripts", "skse"]
root_markers = ["skse64_loader.exe", "skse64_*.dll", "d3d11.dll", "enbseries"]

[game.native_plugins]
dir = "Data/SKSE/Plugins"
kind = "skse"
loader = "skse64_loader.exe"

[game.load_order]
format = "plugins-txt"
plugins_file = "{game}/Plugins.txt"
extensions = ["esm", "esp", "esl"]
star_prefix = true
implicit = ["Skyrim.esm"]
light_extension = "esl"
header = "tes4"

[[tools]]
id = "dyndolod"
name = "DynDOLOD"
exe = ["DynDOLODx64.exe"]
outside_game = true
"#;

pub(crate) struct World {
    pub _tmp: tempfile::TempDir,
    pub root: PathBuf,
    pub _loom: Loom,
    pub game: Game,
}

/// A game at 1.6.1179 from GOG, with `Skyrim.esm` and no mods.
pub(crate) fn world() -> World {
    world_at(Some((0x0001_0006, 0x049B_0000)))
}

/// The same, with the game's file version `(MS, LS)` (or none).
pub(crate) fn world_at(version: Option<(u32, u32)>) -> World {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let plugin = root.join("plugin");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("loom-plugin.toml"), PLUGIN).unwrap();
    let dir = root.join("Test Game");
    std::fs::create_dir_all(dir.join("Data")).unwrap();
    std::fs::write(dir.join("SkyrimSE.exe"), crate::pe::fixtures::fake_pe(version, None)).unwrap();
    std::fs::write(dir.join("goggame-1711230643.info"), b"{}").unwrap();
    std::fs::write(dir.join("Data").join("Skyrim.esm"), crate::loadorder::fake_tes4(&[], 1)).unwrap();
    let loom = Loom::open(root.join("home")).unwrap();
    loom.plugins.install_dir(&plugin).unwrap();
    let game = loom.add_game("testgame", Some(&dir)).unwrap();
    World { _tmp: tmp, root, _loom: loom, game }
}

impl World {
    /// A folder under the test root holding `files` (a stand-in for an archive).
    pub fn folder(&self, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let dir = self.root.join("src").join(name);
        for (rel, bytes) in files {
            let p = crate::paths::join_rel(&dir, rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        }
        dir
    }

    pub fn mod_file(&self, mod_name: &str, rel: &str) -> PathBuf {
        crate::paths::join_rel(&self.game.mods_dir().join(mod_name), rel)
    }
}
