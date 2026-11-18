# Loom on Linux (Proton)

Loom is a native Linux program here. The library is `~/.local/share/Loom`
(or `LOOM_HOME`); every path in and out is a Linux path.

## How a game runs

`loom launch` (and `loom tool run`) mounts the profile's view with FUSE at
`~/.local/share/Loom/games/<id>/view`: the enabled mods in priority order
over the game folder, with the overwrite folder (or a tool's generated mod)
as the writable layer. The game folder itself is never written.

- **The view ignores case**, as Windows does: `Data/Textures` from one mod and
  `data/textures` from another merge into one folder. Do not rename mod
  folders to fix case.
- **Windows programs run under Proton**, the way Steam starts them: the
  Steam Linux Runtime, then `proton waitforexitandrun <exe>`. Loom waits until
  every Windows process in the prefix exits, so a launcher (SKSE's
  `skse64_loader.exe`) that starts the game and quits is fine. Then the view
  is unmounted.
- **Which Proton:** the one chosen for the game in Steam (Properties →
  Compatibility), else the one that last ran its prefix, else Steam's
  default, else the newest installed. `loom game` and `loom_doctor` show
  problems with it.
- **The prefix** is `steamapps/compatdata/<appid>/pfx`. Windows user folders
  map into it: `%LOCALAPPDATA%` is
  `pfx/drive_c/users/steamuser/AppData/Local`, `%MYGAMES%` is
  `pfx/drive_c/users/steamuser/Documents/My Games`. Loom writes the load order
  there (`.../AppData/Local/Skyrim Special Edition/Plugins.txt`) and reads
  logs from there (`.../My Games/Skyrim Special Edition/SKSE/*.log`).
- **Tool arguments** get Wine paths: `{game}` becomes
  `Z:\home\<user>\.local\share\Loom\games\<id>\view`, files in the prefix
  become `C:\users\steamuser\...`. Pass Linux paths to Loom itself; Loom
  converts what it hands to Windows programs.
- **Steam's Play button starts the game without mods.** Start it with
  `loom launch <game> --exe <id>` (e.g. `--exe skse`).

## Requirements

- FUSE: `/dev/fuse` and `fusermount3` (package `fuse3`). Hook mode
  (`--mode hook`) is Windows-only.
- Steam running (it can stay minimized). Games call the Steam API.
- The game started once from Steam, so Proton has created its prefix.
- `.7z`/`.rar` archives: `7z` (package `7zip` or `p7zip`) or `bsdtar`.
- `loom nexus login`: a Chromium-based browser (Chromium, Chrome, Brave,
  Edge), or `--browser <path>`.

## When it doesn't start

| Message | What to do |
|---|---|
| `Steam is not running` | Ask the user to open Steam, then retry. |
| `the game's Proton prefix ... doesn't exist yet` | The user starts the game once from Steam and quits. |
| `no Proton is installed` | The user picks a Proton in Steam (game Properties → Compatibility). |
| `the view is in use by ...` | A program started from Loom still runs; wait for it or close it. |
| `... is still mounted from an earlier run` | A Loom run was killed. Run `fusermount3 -u -z <view>`, then retry. |
| `no Proton prefix for <game>` | The game isn't in a Steam library. Set `prefix` (the `.../pfx` folder) and `proton` (the Proton folder) in `~/.local/share/Loom/games/<id>/instance.toml`. |

The game's own crash logs are in the prefix (see `references/crashes.md` for
what to read); Proton's log appears when the user sets `PROTON_LOG=1`, in
`~/steam-<appid>.log`.
