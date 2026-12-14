# Fixing a setup: the doctor loop

Always this loop:

1. `loom_doctor`. Every problem has a `code`, a `message` and usually a `fix`.
2. Apply the fix with the matching tool:
   - `missing-master`: the plugin needs a file nobody provides. Find and install
     the mod that provides it (`references/mods.md`), or disable the plugin
     (`loom_load_order_set_active`, active=false).
   - `inactive-master`: activate the master (`loom_load_order_set_active`).
   - `master-order`: `loom_load_order_sort`.
   - `mod-missing`: the mod's folder is gone; `loom_mod_remove`.
   - `overwrite-not-empty`: offer `loom_overwrite_to_mod` so the files are kept
     as a mod.
   - `file-conflicts`: informational. Inspect with `loom_conflicts` and reorder
     (`loom_mod_move`) only if the user wants a different winner.
   - `native-plugin-incompatible`: a plugin DLL will not load on this game version
     (built for another version, or it needs a newer script extender). The
     message names the mod and the reason. Install the build for the game's
     version (`references/mods.md`, "Pick the right build"; for a FOMOD mod,
     `loom_mod_reinstall`) or update the script extender mod. If no such build
     exists, disable the mod and tell the user.
   - `dll-conflict`: two mods provide the same DLL with different contents; only
     the higher one is used. Usually the lower mod ships an old copy of a
     library another mod needs (a framework bundled inside a bigger mod). Keep
     the newer one on top (`loom_mod_move`) or remove the stale copy.
   - `stale-shader-feature`: an old Community Shaders add-on (Grass Lighting,
     Screen Space Shadows, ...) sits above a newer install of the same feature
     and overrides its shaders. Disable the add-on (`loom_mod_set_enabled`) when
     the core mod already includes the feature. This also rebuilds the shader
     cache, which takes many minutes once.
   - `native-loader-missing`: script extender plugins are installed but the
     extender itself is not. Install it (it lands at the game root of the view).
3. `loom_doctor` again, until no `error` remains. Explain what you changed.

## Load order notes (Bethesda games)

- Game masters and Creation Club content are implicit and always first. A patch
  that needs the full Creation Club set is useless if the user owns only some of
  it: remove the patch rather than leaving a missing master.
- `loom_load_order_move` places a plugin at a position (0 loads first), for
  mods whose instructions say "load after X". Run `loom_load_order_sort` first,
  then make targeted moves.
- Don't hand-edit `Plugins.txt`; Loom writes it on launch.

## Testing a start

The doctor reads files; only the game proves a setup. `loom_launch` with a
`timeout` (minutes, not seconds: many plugins load slowly through the virtual
file system) starts the game, stops it, and returns the logs written during the
run with the lines that look like problems (`logs[].findings`): plugins
disabled as incompatible, errors, missing files. A plugin named there is the
mod to fix. Start through the script extender's executable, or its plugins
never load (`references/tools.md`).

If the game crashes instead, read `references/crashes.md`.

## When the doctor is clean but the game misbehaves

Check the mod versions against the game version (`references/mods.md`, "Pick the
right build"), the launch executable (`references/tools.md`) and the mod's
requirements on its Nexus page. Wrong-version DLL mods are the most common cause.
