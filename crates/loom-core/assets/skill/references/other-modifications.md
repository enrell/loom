# Profiles, generated files and other kinds of modification

## Profiles

A profile is an independent mod list (and load order) for one game.
`loom_profiles` lists them, `loom_profile_create` makes one, `loom_profile_switch`
changes the active one. Suggest a new profile before big experiments (a
translation pass, a large overhaul) so the working setup stays intact. Don't
switch or delete profiles the user didn't mention.

## The overwrite folder and generated mods

Anything the game or a tool writes inside the view lands in the profile's
`overwrite` folder, never in the game folder. `loom_doctor` reports
`overwrite-not-empty` when files pile up. Offer `loom_overwrite_to_mod` to keep
them as a named mod (save-independent config, generated patches, tool output),
or leave them if they are throwaway.

## Games where every mod is its own folder

Stardew Valley, The Witcher 3, Bannerlord, RimWorld and similar use a
`package` layout: each mod folder in the archive becomes `<mods dir>/<folder>`.
No plugin load order; priority only matters for file conflicts. Check the
install result's `layout` for the folders it created.

## Loose-file games

Cyberpunk 2077, Hogwarts Legacy, Valheim and similar drop files under a fixed
folder. Archives that include the full path (`archive/pc/mod/...`) are placed
correctly; if the result's `layout` looks wrong, the game plugin's markers need
fixing (`references/plugins.md`), not the files.

## Changes Loom doesn't model

If a request is outside what the tools do (editing game config by hand, game
.ini tweaks, save editing), say so and, when it is safe, give the user the steps
instead of improvising inside the game folder. Config files the game reads from
Documents or AppData are real files outside Loom's view unless the plugin maps
them.
