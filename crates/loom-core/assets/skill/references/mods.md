# Installing and managing mods

**Installing never copies anything into the game folder.** `loom_mod_install` and
`loom_nexus_download` (which installs by default) extract the archive into Loom's
mod store; the VFS projects it into the game at launch. This includes "root" mods
that normally sit next to the game exe (SKSE, Engine Fixes preloader, ENB, DLL
loaders): the game plugin's layout rules detect them and place them at the root
of the view. The result of every install lists what landed where (`layout`,
`contents`: top-level folders, plugin files, DLLs), so there is nothing to
inspect afterwards. For anything else, `loom_mod_files` lists a mod's files.

**Do not use a shell, 7-Zip or file copies to install or repair a mod.** Loom
does what those would do, and every manual step is a step that can go wrong
(a wrong folder, the wrong build, a mod no longer in sync with its archive).

## Pick the right build

Script extender mods (SKSE plugins, DLLs) ship one build per game version and
store (Skyrim: 1.5.97, 1.6.x, 1.7.x; GOG and Steam differ). Loom knows the game's
version: `loom_game_info` returns `runtime` (`1.6.1179`, `gog`). Then:

- `loom_nexus_files` rates every file, **old ones included**, against that
  runtime (`fit`: `match` or `mismatch`, with the reason) and names the file a
  download takes (`recommended`, plus `recommended_note` when that is an old
  build). Old files are where authors keep the builds for earlier versions: a
  file saying "for game versions v1.5.x / v1.6.x" fits 1.6.1179. Never conclude
  that no build exists because the current files are for 1.7.x: read the old
  ones. `loom_nexus_download` without `file_id` takes `recommended`, which is
  the newest old build that fits when every current file is for another version.
- FOMOD installers are answered by the same version (`references/fomod.md`).
- `loom_doctor` reads every SKSE plugin DLL and reports ones that will not load
  (`native-plugin-incompatible`) before the game is started.

Only when neither current nor old files fit, say so instead of installing an
incompatible one. Pass `file_id` only to override Loom, e.g. when a mod's
description says a specific file is needed.

## Full flow: download and install

1. `loom_nexus_status`: is an API key or a captured browser session in place?
   If not, ask the user once to add an API key (premium) or sign in in
   Settings → Nexus Mods (free). Loom keeps the session. If a session download
   fails with a stale session or Cloudflare error, wait about a minute and retry
   once; if it fails again, stop and tell the user.
2. `loom_nexus_search` (game id, query) to find the mod and its id. **Ids come
   from search results, not from memory**; a wrong id installs a different mod.
   The search takes filters too (`category`, `language`, `min_downloads`,
   `min_endorsements`, `updated_days`, `has_updates`, `adult`, `sort`), the
   same ones the desktop app's Browse page offers.
3. `loom_nexus_mod` (URL, or `game` + `mod_id`): README, requirements. Install
   requirements first.
4. `loom_nexus_download` with `expect` set to the mod's name, or
   `loom_nexus_install_many` for a list. With `expect` Loom refuses a mod whose
   page title doesn't match, before downloading anything. The result's
   `dependencies` lists required mods that are missing, disabled, outside
   Nexus, or DLC. A missing one carries the Nexus name and mod id: a plugin
   file is often not named after the mod. Install those, then continue.
   Requirements of the other edition (SKSEVR on Skyrim SE) are left out;
   `optional: true` ones are the author's extras, so mention them instead of
   installing them.
   Nexus requirements don't cover patches for mods already in the list: when
   a new mod overlaps one you have (a UI replacing the same menus, two follower
   frameworks, two loot menus), read `loom_mod_conflicts` after the install
   and keep one.
5. `loom_load_order_sort` once at the end, then the doctor loop
   (`references/doctor.md`).

`loom_nxm_download` takes an `nxm://` link ("Mod Manager Download" button).
Downloads are named `<mod>-<id>-<file>.<ext>`, reused when already present, and
refused up front when the disk can't hold them (`loom_downloads` lists them,
`loom_downloads_clean` frees the space; mods stay installed). Once its mod is
installed, a Nexus archive is deleted (setting `keep_downloads` keeps them),
except when FOMOD answers were guessed; `loom_fomod_options` and
`loom_mod_reinstall` download it again when needed. `loom_disk_usage` says
where the space goes when the user asks what is filling the disk.

From a file the user already has: `loom_mod_install` with the archive path
(.zip/.7z/.rar) or a folder; `name` renames, `replace` overwrites a mod of the
same name.

## Installing many mods

Read `references/big-installs.md`.

## Managing

- `loom_mods` lists mods in priority order. `loom_mod_move` changes priority
  (0 wins), `loom_mod_set_enabled` toggles, `loom_mod_remove` deletes (ask first).
- `loom_mod_reinstall` installs a mod again from its archive (downloading it
  again if needed) keeping its place; use it to answer a FOMOD differently.
- `loom_conflicts` shows files more than one enabled mod provides; the higher
  mod wins. Reorder only if the user wants a different winner.
- Translation mods should sit directly above the mod they translate.

## 7-Zip

`.zip` is built in. `.7z` and `.rar` need 7-Zip (or Windows' `tar.exe`, which
reads many 7z/RAR files). If install fails with "no program to extract", tell the
user and, with their OK, run `winget install 7zip.7zip` on Windows or install
`p7zip`/`7zz` on Linux, then retry the same install.
