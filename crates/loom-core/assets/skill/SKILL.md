---
name: loom
description: Manage PC game mods with Loom — install game support, install and order mods, fix load orders and broken setups, download from Nexus Mods, run modding tools (translators, xEdit, BodySlide) and launch modded games. Use when the user asks about mods, load order, plugins (.esp/.esm/.esl), mod conflicts, Nexus Mods, or modding games like Skyrim, Fallout, Starfield, Cyberpunk 2077, The Witcher 3 or Stardew Valley.
---

# Loom

Loom is a mod manager that never touches the game folder. Mods live in Loom's own
library and a virtual file system (VFS) projects them into the game when it runs.
Everything the game or a tool writes goes to a per-profile `overwrite` folder or a
"Generated - <tool>" mod. So "installing a mod" means extracting it into the
library: nothing is copied into the game, and nothing needs to be undone there.

Use the Loom MCP tools (`loom_*`). Without MCP, the `loom` command line does the
same things (`references/cli.md`).

## Introduce yourself first

If the user is new or asks what Loom can do: explain the paragraph above in two
or three sentences, then check where they stand with `loom_games` (games set up),
`loom_nexus_status` (downloads ready?) and `loom_doctor` for a game that already
has mods. Offer the next step that fits (set up a game, install a mod, fix a
problem). Do not run long operations before they ask.

## Concepts

- **Game support is a plugin.** If a game isn't available, search the reviewed
  marketplace (`loom_market_search`), install its plugin (`loom_market_install`),
  then set the game up (`loom_game_add`).
- **Mods are ordered; index 0 has the highest priority** and wins every file
  conflict. New mods go to the top, enabled.
- **Plugin load order** (Bethesda games: .esm/.esp/.esl) is separate from mod
  priority. Masters must load before the plugins that need them.
- **Profiles** are independent mod lists for the same game.
- Library location: `%LOCALAPPDATA%\Loom` on Windows, `~/.local/share/Loom`
  on Linux (or `LOOM_HOME`); mods in `games/<id>/mods/`, downloads in
  `games/<id>/downloads/`.

## Which reference to read

Read the file that matches the request before acting; read several if needed.

| The user wants to… | Read |
|---|---|
| install, download, update, order or remove mods; pick the right build for their game version; Nexus Mods; `.7z`/`.rar` problems | `references/mods.md` |
| a mod's installer asks questions (FOMOD), or an install picked the wrong option or build | `references/fomod.md` |
| install many mods, a whole modlist, "make my game look better" | `references/big-installs.md` |
| fix a broken setup, missing masters, load order errors, conflicts | `references/doctor.md` |
| add a game, find or install game support, write or validate a plugin | `references/plugins.md` |
| run translators, xEdit, BodySlide, patchers; launch the game (SKSE); start a game at a scene from a scene catalog | `references/tools.md` |
| distant LOD (xLODGen, TexGen, DynDOLOD), grass cache, cleaning masters; a tool window seems stuck | `references/lod.md` |
| the game or a tool crashed, closes to desktop (CTD) or freezes; find out why | `references/crashes.md` |
| use the command line instead of MCP, scripts, `--json`, settings | `references/cli.md` |
| profiles, the overwrite folder, one-folder-per-mod games, anything else | `references/other-modifications.md` |

## Rules

- Never delete or move files in the game folder yourself; Loom never needs it.
- Never extract archives, run 7-Zip or copy mod files by hand: use
  `loom_mod_install` (FOMOD answers: `references/fomod.md`) and `loom_mod_files`
  to look inside a mod. Never read Loom's `config.toml` or print the Nexus API
  key or cookies.
- Mod ids come from `loom_nexus_search`, not memory; pass `expect` with the name
  when installing.
- Before saying a mod has no build for the game's version, read its old files:
  `loom_nexus_files` lists them by default and rates each one.
- When `loom_nexus_status` reports no Cloudflare clearance, offer
  `loom_nexus_login`: it opens a browser window the user signs in to. It is
  interactive, so ask before running it.
- Ask before removing mods (`loom_mod_remove` is irreversible) or changing
  profiles the user didn't mention.
- Only call `loom_launch` when the user asked to play: it starts the game.
- Prefer reviewed marketplace plugins over `loom_plugin_add` with arbitrary
  import paths.
{{WSL}}
- After any change to mods or plugins, finish with `loom_doctor` and report what
  you changed and what is left.
