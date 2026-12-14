# Scene shortcuts

Status: design note and first slice (Ren'Py only), November 2026.

Story-driven games, visual novels above all, ship their whole scene graph in
the build. A player who wants a later chapter, or to replay one scene, has to
sit through everything before it. If someone has mapped a game (which labels
exist, which values a scene needs), Loom can start a new game right there, and
it can do that without writing anything into the game folder: the shortcut is
one more file that the virtual file system projects into the game.

## The mechanism

Three parts:

- **A catalog**: data, one JSON file per game. It lists the game's scenes and
  a few named shortcuts. Catalogs live outside Loom and outside plugins, in
  folders named by the `catalog_dirs` setting. Loom ships none, and a catalog
  can stay private to the person who wrote it.
- **An engine adapter**: code in `loom-core` (`scenes.rs`) that knows how one
  engine can be made to start at an entry point. The catalog's `engine` picks
  it. The first one is `renpy`. Like every capability in the core, an adapter
  names an engine, never a game.
- **A generated mod**: `Generated - Scenes`. Applying an entry replaces the
  mod's content with the adapter's files and enables the mod in the active
  profile. From then on it is an ordinary mod: it shows in the mod list, it
  can be reordered, disabled or removed, and `loom doctor` sees it.

```
loom config set catalog_dirs "D:\Catalogs"     # holds <game id>.json
loom scenes list <game> [--tag <tag>]          # shortcuts, scenes, what is applied
loom scenes apply <game> <id>                  # writes Generated - Scenes
loom launch <game>                             # New game: it opens at the scene
loom scenes clear <game>                       # or disable the mod
```

MCP: `loom_scenes`, `loom_scene_apply`, `loom_scene_clear`. Every command
takes `--json`.

## Catalog format (version 1)

`<catalog dir>/<game id>.json`, where `<game id>` is the Loom game id (the one
from the game's plugin). The first folder in `catalog_dirs` that has the file
wins. Unknown fields are an error, so typos don't pass unnoticed.

| Field | |
|---|---|
| `format` | `1`. |
| `game` | The Loom game id; must match the file name. |
| `engine` | Adapter id (`renpy`). A catalog for an engine without an adapter can be listed but not applied (`can_apply: false`). |
| `title` | Optional, for display. |
| `state` | Optional object: values set before every jump. |
| `shortcuts` | Named entry points, each with a `label`. |
| `scenes` | The scene index. A scene without a `label` is listed but can't be applied. |

Each shortcut or scene:

| Field | |
|---|---|
| `id` | 1 to 64 letters, digits, `-`, `_` or `.`; unique across shortcuts and scenes. |
| `title` | What the entry is. |
| `label` | Where the engine enters it. For Ren'Py, a label name (`chapter2`, `ch2.part_b`). |
| `tags` | Optional; `loom scenes list --tag` filters by them (case-insensitive). Loom gives no tag a meaning. |
| `state` | Optional object: values set right before the jump, on top of the catalog's `state`. Keys are variable names or dotted paths (`persistent.route_a`); values are any JSON. |
| `requires`, `sets` | Optional strings: what the game checks before the scene and what it changes, as the author wrote them. Shown, never evaluated. |
| `confidence` | Optional: `observed` (seen in the game's files), `inferred` (deduced; may not exist in this build; apply warns), `unknown`. |
| `notes` | Optional free text. |

```json
{
  "format": 1,
  "game": "mygame",
  "engine": "renpy",
  "state": { "text_speed": 0 },
  "shortcuts": [
    { "id": "late", "title": "Chapter 3 with route A open", "label": "chapter3",
      "state": { "persistent.route_a": 10 } }
  ],
  "scenes": [
    { "id": "s1", "title": "Chapter 2 opening", "label": "chapter2", "tags": ["chapter-2"],
      "requires": ["persistent.route_a > 9"], "confidence": "observed" }
  ]
}
```

The format is a neutral subset of what a per-game scene index usually holds.
Tool-specific fields (executor names, save-file paths, platform paths) have no
place in it; a catalog owner who keeps a richer format exports to this one.

## The Ren'Py adapter

`loom scenes apply` writes one file, `game/loom_scene_jump.rpy`, into
`Generated - Scenes`. The game's `game/` folder therefore gets this file in the
virtual view, never on disk. The file:

1. at `init 999`, maps the label `start` to its own label through
   `config.label_overrides`, so "Start" on the main menu goes there;
2. in that label, sets each `state` value (`persistent.x` included) and jumps
   to the entry's label.

Loading a save is not affected. Notes on its behaviour:

- **Compiled copies.** Ren'Py compiles the file to `loom_scene_jump.rpyc` next
  to it. Inside the view that write lands in the profile's overwrite folder,
  and Ren'Py loads a `.rpyc` even when its `.rpy` is gone. So the redirect only
  happens while `loom_scene_jump.rpy` itself is in the game folder the game
  sees: disabling the mod switches the shortcut off even if the compiled copy
  stays. `apply` and `clear` also delete that copy from every profile's
  overwrite folder.
- **What a jump skips.** Values that `label start` sets with `$` are not set,
  unless the catalog puts them in `state`. `default` statements still apply.
- **`start` itself** can't be an entry (the redirect would loop). A game that
  jumps to `start` again later re-enters the shortcut.
- **Persistent values.** `persistent.*` keys in `state` are saved by the game in
  its own persistent data, outside the game folder. Disabling the mod does not
  undo them. Catalogs should only set persistent values that the scene needs.
- Labels and state keys are checked (identifiers only) before anything is
  written, so a catalog can't inject script code; values are written as Python
  literals.

## Profiles and reversibility

`Generated - Scenes` is one mod folder, like every Loom mod and like a tool's
generated mod. When `apply` creates it, it goes to the top of every profile and
is enabled only in the active one. `apply` always enables it in the active
profile. Applying another entry replaces the content for every profile that has
the mod enabled. Undo is `loom scenes clear` (the mod and the compiled copies
go) or disabling the mod in a profile.

What Loom can't undo is what the game itself saves outside its folder: saves
and persistent data (see above).

## Coming from a standalone launcher

A launcher that keeps per-game scene indexes and patches files into game
folders maps onto Loom like this:

- **Replaced by Loom:** the list of installed games (`loom game list`, one small
  data-only plugin per game), launching (`loom launch`), and every action that
  writes a script into the game folder to jump to a scene. These become
  catalog entries applied into `Generated - Scenes`.
- **Kept by its owner:** the analysis, notes, the richer per-game data and an
  exporter from that data to this catalog format. Actions for engines that have
  no adapter yet also stay, until one exists. That includes edits to save files
  outside the game folder, which the VFS does not cover.

## Next

- A Ren'Py in-game picker: one generated file with every catalog entry behind
  a key, instead of one shortcut per apply.
- Shortcuts with only persistent `state` (unlocks applied at start, no jump).
- More adapters. A web game (SugarCube and the like) can get a patched copy of
  its `index.html` in the generated mod. Engines that keep progress in save
  files outside the game folder (Godot, Unity) need per-profile save handling
  first (ROADMAP item 9).
- Desktop app: a Scenes view over the same three operations.
- Open question: whether a game plugin may bundle a catalog for its own game
  (data-only plugins already allow `.json`).
