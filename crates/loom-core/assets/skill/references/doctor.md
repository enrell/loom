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
3. `loom_doctor` again, until no `error` remains. Explain what you changed.

## Load order notes (Bethesda games)

- Game masters and Creation Club content are implicit and always first. A patch
  that needs the full Creation Club set is useless if the user owns only some of
  it: remove the patch rather than leaving a missing master.
- `loom_load_order_move` places a plugin at a position (0 loads first), for
  mods whose instructions say "load after X". Run `loom_load_order_sort` first,
  then make targeted moves.
- Don't hand-edit `Plugins.txt`; Loom writes it on launch.

## When the doctor is clean but the game misbehaves

Check the mod versions against the game version (`references/mods.md`, "Pick the
right build"), the launch executable (`references/tools.md`) and the mod's
requirements on its Nexus page. Wrong-version DLL mods are the most common cause.
