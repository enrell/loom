# Loom

**A mod manager that never touches your game folder.**

Loom projects your mods into the game through a virtual file system
([openvfs](https://github.com/enrell/openvfs)). The game sees every enabled mod, in
your priority order, while its real folder stays byte-for-byte the way the store
installed it. Whatever the game writes lands in a per-profile *overwrite* folder.
Uninstall Loom and nothing is left behind.

![Mods](docs/screenshots/mods.png)

## Highlights

- **Every game is a plugin.** The core knows no game. Support comes from small,
  declarative `loom-plugin.toml` files installed Go-style from their repository
  (`github.com/owner/repo/dir@v1.2.0`). Plugins can't contain code, so installing
  one can never run anything.
- **Nexus Mods built in.** Browse, search and download inside the app. *Mod Manager
  Download* links go straight to Loom, which downloads and installs them. Premium
  accounts paste an API key; free accounts sign in once and Loom keeps the session.
- **Built for AI agents.** Everything the app does is also a CLI command (`--json`)
  and an MCP tool. Agents can download from Nexus and install end to end, and
  `loom doctor` reports every problem with a code and the command that fixes it,
  including script extender DLLs that will not load on the game's version, read
  from the files without starting the game. FOMOD installers are run for you and
  answered by the game's version (the build for GOG 1.6.1179, not the first folder).
- **Tools inside the view.** Translators (SSE Auto Translator, xTranslator), xEdit,
  BodySlide, Nemesis and friends run against the modded game without deploying
  anything. Their output becomes a regular, toggleable *Generated* mod.
- **A marketplace made of links.** [`marketplace/`](marketplace) lists reviewed
  plugins, each pinned to a content hash. Add one by pull request; automated checks
  and a review agent assess it.

## A tour

| | |
|---|---|
| ![Browse Nexus Mods](docs/screenshots/nexus.png) **Browse Nexus Mods.** Search the whole catalog, most endorsed first, and narrow it down by category, language, downloads, endorsements and dates. | ![A Nexus mod page](docs/screenshots/nexus-mod-12604.png) **Mod pages.** Description, requirements and files, with a warning when a requirement isn't installed. |
| ![Load order](docs/screenshots/order.png) **Load order.** Masters first, every plugin after its masters. | ![Plugins](docs/screenshots/plugins.png) **Game support.** Every game is a plugin; add or remove them here. |
| ![Problems](docs/screenshots/problems.png) **Problems.** Each issue comes with a fix you can apply. | ![Tools](docs/screenshots/tools.png) **Tools.** Run editors and translators in the virtual view. |
| ![Downloads](docs/screenshots/downloads.png) **Downloads.** Nexus downloads and their progress. | ![Settings](docs/screenshots/settings.png) **Settings.** Nexus account, launch mode, AI agents. |

## Supported games

Official plugins (in [`plugins/`](plugins)): Skyrim Special Edition / Anniversary
Edition, Skyrim, Fallout 4, Fallout: New Vegas, Fallout 3, Oblivion, Starfield,
Cyberpunk 2077, The Witcher 3, Stardew Valley, Mount & Blade II: Bannerlord,
Valheim, RimWorld, Kingdom Come: Deliverance, Darkest Dungeon, Hogwarts Legacy.
Adding one is a TOML file: see [docs/PLUGINS.md](docs/PLUGINS.md).

## Requirements

Windows, or Linux with Steam and Proton.

**Windows**

- **WinFsp** for the mount mode: `winget install WinFsp.WinFsp`. Without it, games
  run through openvfs's per-process hook.
- **7-Zip** for `.7z` and `.rar` archives, which is most of Nexus:
  `winget install 7zip.7zip`. Loom finds it on `PATH` and in the usual install
  folders. `.zip` works out of the box.

**Linux**

- **FUSE** (`fuse3`: `/dev/fuse` and `fusermount3`). The view is a FUSE mount
  (openvfs-fuse) that ignores case the way Windows does, so mods that spell
  `Data/Textures` and `data/textures` differently still merge.
- Windows games installed through **Steam**, started once from Steam so Proton has
  made the game's prefix. Loom runs the game, and every tool, with the Proton Steam
  uses for it, inside the Steam Linux Runtime, and writes the load order into the
  prefix (`steamapps/compatdata/<appid>/pfx`). Steam must be running.
- **7-Zip** (`7z`) or `bsdtar` for `.7z` and `.rar` archives.
- The library is `~/.local/share/Loom`. Steam's Play button starts the game
  without mods; use `loom launch` or the app.

## Quick start

Install from source (below), open the app, pick your game and install mods from
*Browse* or by dropping archives on the window. The same from a terminal:

```
loom market install skyrimse            # add game support (hash-verified)
loom game add skyrimse                  # finds the game (Steam, GOG, registry)
loom nexus login                        # sign in, or refresh Cloudflare when an account is already saved
loom nexus renew                        # new clearance only; no password form
loom nexus download skyrimse 12604      # download + install from Nexus Mods
loom mod install skyrimse SkyUI.7z      # or install an archive you already have
loom mod fomod skyrimse Some.7z         # a FOMOD installer's options and the answers Loom would use
loom mod reinstall skyrimse "Some Mod" --choice "2K textures"
loom order sort skyrimse                # masters first, every plugin after its masters
loom doctor skyrimse                    # problems + the command that fixes each
loom launch skyrimse --exe skse         # play, with mods, game folder untouched
loom launch skyrimse --exe skse --timeout 300   # test a start; returns the game's log findings
loom tool run skyrimse sse-at           # a tool in the virtual view → "Generated - …" mod
```

Add `--json` to any command for machine-readable output. Mods and downloads live in
`%LOCALAPPDATA%\Loom` (or `LOOM_HOME`), never in the game folder.

## AI agents (MCP + skill)

On first launch the desktop app offers a wizard that connects the AI coding agents
you have (Claude Code, Claude Desktop, Codex CLI, Cursor, VS Code Copilot, OpenCode,
Gemini CLI, Antigravity CLI, Grok CLI, Pi, MiniMax Code, DeepSeek Harness) to Loom, on
this PC and in each WSL distribution where they are installed. It registers Loom's MCP
server in each one's config (merging, with a one-time backup) and installs the Loom
skill in agents that read [Agent Skills](https://agentskills.io). Agents you install
later are added from **Settings → AI agents**.

![Agent setup](docs/screenshots/agents-wizard-choose.png)

```
loom agents list                # agents on Windows and in each WSL distro, and whether Loom is set up
loom agents setup --all         # everywhere at once; or: loom agents setup claude-code --in wsl
loom agents remove cursor
loom agents skill <dir>         # write the skill folder, e.g. to upload elsewhere
```

The agent gets typed tools (`loom_nexus_download`, `loom_mod_install`,
`loom_load_order_sort`, `loom_doctor`, `loom_tool_run`, …). The **skill** is a folder
(`loom/SKILL.md` plus `references/`) that teaches how Loom works: installing writes
only into Loom's library and the virtual file system projects it into the game, so
an agent can go from "install these mods" to a working, doctor-clean setup without
touching the game folder. `SKILL.md` is a short entry point; the agent reads
`references/` (mods, FOMOD, big installs, doctor, plugins, tools, CLI, other modifications) only when the
task needs it. Sources: [`crates/loom-core/assets/skill`](crates/loom-core/assets/skill).
Agents inside WSL are configured from Windows (`--in wsl`, or automatically with `--all`):
Loom writes into the distro's home and starts as `/mnt/c/.../loom.exe mcp` through WSL's interop, so
it works with the Windows Loom library. They get a skill of their own, which says they are in
WSL and what needs the Windows side. Re-run `loom agents setup` after updating Loom to refresh the installed copy.

Any other MCP client can run `loom mcp` (or `loom-desktop.exe mcp`) on stdio.

## Building

Loom builds against a sibling checkout of openvfs. Tasks live in the
[`Justfile`](Justfile) (`just` lists them): `just check`, `just install`, `just dev`.

```
git clone https://github.com/enrell/openvfs
git clone https://github.com/enrell/loom
cd loom
cargo test --workspace                  # core, CLI, MCP (+ an end-to-end test)
cd apps/desktop && bun install && bunx tauri build   # or npm ci && npx tauri build
```

### Installing from source

The install scripts build this checkout (cloning openvfs next to it if needed) and
install Loom for your user, with no admin or root needed:

```
.\scripts\install.ps1              # Windows: %LOCALAPPDATA%\Programs\Loom, PATH, Start menu, Apps & features
scripts/install.sh                 # Linux: ~/.local/bin + app launcher entry and icons
```

Run the script again with `-Update` / `--update` to pull loom and openvfs and rebuild
only if something changed; updating works while Loom is open. `-Nxm` / `--nxm` makes
Loom the handler for Nexus "Mod Manager Download" links (uninstalling gives them back
to the previous handler). `-CliOnly` / `--cli-only` skips the desktop app, and
`-Uninstall` / `--uninstall` removes everything except your mod library. On Linux the
desktop app needs WebKitGTK
([Tauri prerequisites](https://v2.tauri.app/start/prerequisites/#linux)), and
launching games is still Windows-only.

### Inside WSL

The CLI is the same program on both sides, so WSL gets a Linux build of it:

```
scripts/install.sh --cli-only --agents    # from the checkout, inside WSL
```

It reads the library of the Windows Loom (`/mnt/c/Users/…/AppData/Local/Loom`),
so both see the same games and mods, and it translates the game's folder into
a Linux path (`/mnt/c/GOG Games/…`). `--own-library` keeps a library of its own
instead. The AI agents in WSL are configured by the Windows Loom as well, and
get a skill that says they are in WSL: paths are Windows ones there, the game
is started by `loom.exe` (the virtual file system is a Windows driver), and
`references/wsl.md` explains the details.

Building the Linux CLI needs a C toolchain (`cmake`, `make`, `clang`), because
the Nexus client links BoringSSL.

Headless UI work: `npm run build:mock` serves the UI with recorded data, and
`python scripts/ui-shots.py` screenshots every screen with headless Edge.

## Project layout

```
crates/loom-plugin   plugin format + validation
crates/loom-core     the engine (games, mods, profiles, load order, doctor, launch, plugins, marketplace, Nexus, agent skill)
crates/loom-cli      the `loom` command (+ `loom mcp`)
crates/loom-mcp      MCP server
apps/desktop         Tauri 2 desktop app
plugins/             official game plugins
marketplace/         the plugin index, contribution guide and review checklist
docs/                architecture, plugin authoring, roadmap
prototypes/          the Electron / Tauri / egui comparison behind the UI choice
```

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the design,
[docs/ROADMAP.md](docs/ROADMAP.md) for what comes next, and
[CONTRIBUTING.md](CONTRIBUTING.md) to help.

## License

MIT
