# Installing and managing mods

**Installing never copies anything into the game folder.** `loom_mod_install` and
`loom_nexus_download` (which installs by default) extract the archive into Loom's
mod store; the VFS projects it into the game at launch. This includes "root" mods
that normally sit next to the game exe (SKSE, Engine Fixes preloader, ENB, DLL
loaders): the game plugin's layout rules detect them and place them at the root
of the view. Check the result's `layout` to confirm the content landed where
expected.

## Pick the right build

Before choosing a file, read the game's version with `loom_game_info`. GOG and
Steam builds, and runtime versions (for Skyrim SE: 1.5.97, 1.6.x, 1.7.x), need
different files for SKSE, Address Library and every DLL mod. Read the file list
and the mod's requirements (`loom_nexus_mod`) first. If no build exists for the
user's version, say so instead of installing an incompatible one.

## Full flow: download and install, no manual steps

1. `loom_nexus_status`: is an API key or a captured browser session in place?
   If not, ask the user once to add an API key (premium) or sign in in
   Settings → Nexus Mods (free). Loom keeps the session. While the desktop app is
   open it keeps the session warm: if a session download fails with a stale
   session or Cloudflare error, wait about a minute and retry once.
2. `loom_nexus_search` (game id, query) to find the mod.
3. `loom_nexus_mod` (URL, or `game` + `mod_id`): README, requirements, files.
4. `loom_nexus_files` for the file listing and ids.
5. `loom_nexus_download` (mod page URL, `nxm://` link, or `game` + `mod_id`;
   newest main file unless `file_id`). Install requirements first.
   `loom_nxm_download` takes an `nxm://` link ("Mod Manager Download" button).
6. `loom_load_order` / `loom_load_order_sort`, then the doctor loop
   (`references/doctor.md`).

From a file the user already has: `loom_mod_install` with the archive path
(.zip/.7z/.rar) or a folder; `name` renames, `replace` overwrites a mod of the
same name.

## Managing

- `loom_mods` lists mods in priority order. `loom_mod_move` changes priority
  (0 wins), `loom_mod_set_enabled` toggles, `loom_mod_remove` deletes (ask first).
- `loom_conflicts` shows files more than one enabled mod provides; the higher
  mod wins. Reorder only if the user wants a different winner.
- Translation mods should sit directly above the mod they translate.

## 7-Zip

`.zip` is built in. `.7z` and `.rar` need 7-Zip (or Windows' `tar.exe`, which
reads many 7z/RAR files). If install fails with "no program to extract", tell the
user and, with their OK, run `winget install 7zip.7zip` on Windows or install
`p7zip`/`7zz` on Linux, then retry the same install.
