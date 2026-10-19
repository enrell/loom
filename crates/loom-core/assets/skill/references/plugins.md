# Game support plugins

A Loom plugin teaches Loom one game (`kind = "game"`) or adds companion tools to
games other plugins provide (`kind = "tools"`). Plugins are data only
(`loom-plugin.toml`, no programs or scripts), so installing one never runs code.

## Adding a game

1. `loom_games`: games already supported and where they were found.
2. Missing? `loom_market_search` with the game's name, then `loom_market_install`
   (hash-verified, reviewed versions).
3. `loom_game_add` with the game id. It is detected automatically (Steam, GOG,
   registry); pass the install folder if not.
4. `loom_game_info` shows the game's version, executables and mod layout.

Prefer marketplace plugins. Only use `loom_plugin_add` with an import path
(`github.com/owner/repo[/dir][@version]`) when the user asks for that specific
plugin; tell them it is not reviewed.

## Managing plugins

`loom_plugin_remove` removes one. The CLI also has `loom plugin verify` (check
installed plugins against recorded hashes) and `loom plugin check <folder>`.

## Writing or fixing a plugin

The authoring guide is `docs/PLUGINS.md` in the Loom repository. Key points:

- Start from the official plugin closest to the game: `skyrimse`/`fallout4`
  (Bethesda), `stardewvalley`/`witcher3`/`bannerlord`/`rimworld` (one folder per
  mod), `cyberpunk2077`/`hogwartslegacy`/`valheim` (loose files).
- `[game.mods]` decides where archive contents go: `root_markers` (script
  extender DLLs, `bin/`), `data_dir`, `data_markers`, and a `fallback`.
- `[[tools]]` entries need an `agent_notes` text telling agents how to use them.
- Validate with `loom plugin check <folder>` before proposing it.
