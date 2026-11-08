# Writing a Loom plugin

A plugin teaches Loom one game (or adds tools). It is a folder with a
`loom-plugin.toml` — **data only**: Loom refuses plugins that contain programs or
scripts, so installing one can never run code. Allowed files: `.toml`, `.md`,
`.txt`, `.json`, images, and `LICENSE`/`README`-style files; 5 MB at most.

Start from an official plugin in [`plugins/`](../plugins) that looks like your game:

| Game style | Start from |
|---|---|
| Bethesda (`Data/`, `Plugins.txt`) | `skyrimse`, `fallout4`; `oblivion` for timestamp ordering |
| One folder per mod (`Mods/<mod>/…`) | `stardewvalley`, `witcher3`, `bannerlord`, `rimworld` |
| Loose files under a fixed folder | `cyberpunk2077`, `hogwartslegacy`, `valheim` |

## `[plugin]`

| Key | |
|---|---|
| `id` | Import path, `github.com/<owner>/<repo>[/<subdir>]`. Must be where the plugin lives. |
| `version` | `MAJOR.MINOR.PATCH`. The git tag is `v<version>` (or `<subdir>/v<version>`). |
| `kind` | `game` (adds a game) or `tools` (adds `[[tools]]` for games other plugins provide). |
| `name`, `description`, `authors`, `license`, `homepage` | Shown in the marketplace. |

## `[game]`

| Key | |
|---|---|
| `id` | Lowercase slug, unique in the marketplace (`skyrimse`). |
| `nexus_domain` | The game's part of `nexusmods.com/<domain>`, for `nxm://` links. |
| `executables` | `{ id, name, path, args?, default?, optional? }`; paths relative to the game folder; exactly one `default`; script extenders and launchers `optional = true`. |

### `[game.detect]`

Any of `steam` (app ids), `gog` (product ids), `registry` (`{ key = 'HKLM\…', value = "…" }`),
`folder_names` (folder names under Steam libraries / GOG folders); plus `requires`,
files that must exist for a folder to count as the game.

### `[game.mods]` — where archive contents go

Mods are stored relative to the game folder. When installing, Loom walks the
archive breadth-first and stops at the first folder that matches:

- `root_markers` → that folder **is the game folder** (script extender DLLs, `bin/`, …);
- a folder named `data_dir` inside it → also the game folder;
- `data_markers` → that folder **is `data_dir`** (`*.esp`, `meshes`, …).

`fallback` decides when nothing matches: `data` (put it in `data_dir`), `root`, or
`package` — for games where every mod is its own folder: each folder that holds a
data marker (`manifest.json`, `SubModule.xml`) becomes `data_dir/<folder>`.
Markers are names or `*`/`?` globs, matched case-insensitively; a marker may be a
path (`archive/pc/mod`).

FOMOD installers (`fomod/ModuleConfig.xml`) in an archive are run by Loom and
take precedence over the folder walk above. Their destinations are relative to
`data_dir`; a destination that already names `data_dir`, or whose first
component matches a `root_markers` entry, is kept as is. FOMOD conditions are
evaluated against the game's version (the file version of the default
executable) and the files the game and enabled mods provide.

### `[game.native_plugins]` — optional

DLLs that a script extender loads. With it, `loom doctor` reads each plugin that
would be used and reports the ones that won't load on the game's version
(`native-plugin-incompatible`), DLLs two mods provide with different contents
(`dll-conflict`), and plugins without their loader (`native-loader-missing`).

| Key | |
|---|---|
| `dir` | Folder the extender loads plugins from, relative to the game folder (`Data/SKSE/Plugins`). |
| `kind` | `skse`: plugins export `SKSEPlugin_Version` (compatible versions, address library use, minimum extender version). |
| `loader` | The extender's executable, relative to the game folder; also read for its version. |

### `logs` — optional (a key of `[game]`)

Path templates for log files the game and its extenders write; a `*` or `?` may
stand for part of any path component after the variable
(`%MYGAMES%/Skyrim Special Edition*/SKSE/*.log`). After `loom launch`, the logs
modified during the run are returned with the lines that mention errors,
disabled plugins or missing files, and the last lines.

### `[game.load_order]` — optional

Only `format = "plugins-txt"` exists today (Bethesda-style).

| Key | |
|---|---|
| `plugins_file`, `loadorder_file` | Path templates: `%LOCALAPPDATA%`, `%APPDATA%`, `%USERPROFILE%`, `%DOCUMENTS%`, `%MYGAMES%`, `{game}`. For Skyrim SE, name the Steam folder (`Skyrim Special Edition`); Loom writes `Skyrim Special Edition GOG` or `Skyrim Special Edition EPIC` when that is the installed store. |
| `extensions` | Plugin file extensions. |
| `star_prefix` | `*Name.esp` marks active entries (Skyrim SE, Fallout 4, Starfield). |
| `implicit` | Always loaded first, never written. |
| `light_extension`, `max_plugins` | Light plugins don't count toward the limit. |
| `header` | `tes4` or `tes3`: read masters and flags from plugin files. |
| `timestamps` | The game orders by file time: Loom sets the times of plugin files in its mod folders. |

## `[[tools]]`

Companion programs (translators, editors, generators). Loom finds the executable
(user tool folders, `search` templates, the game folder, enabled mods), runs it
**inside the game's virtual view** and saves what it writes as a
`Generated - <name>` mod (`output = "generated-mod"`, the default) or into the
overwrite folder. `{game}` in `args` is the game folder as the tool sees it; `{data}` is a folder of the tool's own under the library. A user folder (`%MYGAMES%`, `%LOCALAPPDATA%`, `%APPDATA%`, `%DOCUMENTS%`, `%USERPROFILE%`) anywhere in an argument is expanded, with the store rule of `plugins_file` (`-I:%MYGAMES%/Skyrim Special Edition/Skyrim.ini` becomes the GOG folder on a GOG game). Before any tool starts, Loom writes the profile's load order to the game's plugins file.
`needs_mount = true` makes the tool start only in a mounted view (WinFsp), for tools the hook cannot redirect; `[[tools.seed]]` (`file`, `content`) writes first-run files into `{data}` when missing. `[[tools.patch]]` (`file`, `find`, `replace`) edits a settings file next to the tool's executable before it starts, once per `find` that is still there; `{game}` in `replace` is the game folder as the tool sees it (BodySlide's `Config.xml` gets the game this way). `outside_game = true` marks a tool that refuses to run from inside the game folder (DynDOLOD): an archive that holds only it is installed into Loom's programs folder instead of as a mod (`C:\Loom\tools` on Windows, since DynDOLOD also refuses folders under the user profile), which Loom always searches. `output_dir = "DynDOLOD_Output"` names a folder next to the executable where the tool writes instead of the game: after a run Loom moves its files (or unpacks the zip the tool left there) into the generated mod, replacing the previous run's. `launcher = true` also offers the tool in the app's Play menu (for tools that need the modded game around them, like LOOT). `agent_notes` tells an agent when and how to run the tool. `homepage` is where users
get it — plugins never ship or download tools.

## Test and publish

```
loom plugin check ./my-plugin          # validates and prints the content hash
loom plugin add ./my-plugin            # install locally
loom game add mygame --path "D:\Games\My Game"
loom mod install mygame some-mod.zip   # check the layout it reports
loom doctor mygame
```

Then follow [marketplace/README.md](../marketplace/README.md).
