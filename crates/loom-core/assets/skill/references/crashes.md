# When the game (or a tool) crashes

Find the evidence first, then name a cause. A crash without evidence is not a
diagnosis: say what is known, what is missing, and how to get it.

## 1. Collect, in this order

Paths are Windows paths (inside WSL see `references/wsl.md`). `<id>` is the
game id, `<docs>` is `Documents\My Games\<game folder>`; GOG and Epic installs
of Skyrim SE use `Skyrim Special Edition GOG` / `... EPIC`.

1. **Loom's run log**: `%LOCALAPPDATA%\Loom\games\<id>\logs\runs.log`, one line
   per game or tool run: `[unix time] <mode> <program> exit <code> after <ms>`.
   The exit code says what kind of end it was; the duration says when:

   | Exit code | Meaning |
   |---|---|
   | `0x00000000` | clean exit (the user quit, or the game closed itself) |
   | `0xC0000005` | access violation: the usual crash to desktop |
   | `0xC0000006` | in-page error: a file the game runs from could not be read (the virtual file system, or the disk) |
   | `0xC0000409` | fail-fast / stack buffer overrun, often a plugin DLL's own check |
   | `0xE06D7363` | unhandled C++ exception |
   | `0xFFFFFFFF` | killed (Task Manager, a timeout) |

   A few seconds: plugin DLLs failing to load. About a minute: data loaded,
   at or near the main menu. Longer: in game (a save, a cell, a script).
2. **The launch result.** When the game was started with `loom_launch`, its
   result carries `logs[]` with `findings` and the last lines (`tail`) of every
   log written during the run. Read them before opening files by hand.
3. **A crash logger's report.** This is the only file that names the faulting
   module and call stack. Skyrim SE/AE: "Crash Logger SSE AE VR" writes
   `<docs>\SKSE\crash-<date>.log`; Fallout 4: "Buffout 4" writes
   `<docs>\F4SE\Crash-<date>.log`. Read the top: the unhandled exception, the
   module and offset, the probable call stack, then the objects listed in the
   registers and stack (they name plugins, forms and mod files). If none is
   installed, say so and offer to install it (`references/mods.md`; find it
   with `loom_nexus_search`, never by id from memory), then ask the user to
   reproduce the crash.
4. **The script extender log**: `<docs>\SKSE\skse64.log` (F4SE, SFSE alike).
   Lines `plugin X.dll (...) loaded correctly (handle N)` map handle numbers to
   DLLs; anything not "loaded correctly" is a lead. The last lines show the load
   phase reached. SKSE message types: 0 PostLoad, 1 PostPostLoad,
   2 PreLoadGame, 3 PostLoadGame, 4 SaveGame, 5 DeleteGame, 6 InputLoaded,
   7 NewGame, 8 DataLoaded. A log that ends after "sending message type 8 to
   plugin 27" only says the crash came after DataLoaded; it does not accuse
   plugin 27. Each plugin also writes its own log in the same folder.
5. **Windows.** Application event log, Event ID 1000 ("Application Error"):
   faulting application, faulting module, exception code, offset. Dumps in
   `%LOCALAPPDATA%\CrashDumps` exist only when Windows Error Reporting is set
   to keep them. Event 1001 "LiveKernelEvent" 117, 141 or 193 means the graphics
   driver reset: a driver or overclock problem, not a mod.
6. **Loom itself.** The desktop app logs its own panics to
   `%LOCALAPPDATA%\Loom\logs\desktop.log`.

## 2. Read the evidence

- Faulting module is a plugin DLL (`Data\SKSE\Plugins\*.dll`): that mod. Most
  often a build for another game version: run `loom_doctor` (it reads every
  plugin DLL) and pick the matching build with `loom_nexus_files`.
- Faulting module is the game executable: follow the crash logger's call stack
  and object list to the mod; with no crash logger there is no culprit yet.
- `0xC0000006`, or read errors on paths inside Loom's view
  (`%LOCALAPPDATA%\Loom\games\<id>\view`): the virtual file system. Compare one
  launch in the other mode (`loom config set launch_mode hook`, then back to
  `auto`), and check the WinFsp version and the disk.
- Crash during plugin loading, missing masters, wrong load order:
  `references/doctor.md`.
- Crash only when loading a save but not on a new game: a mod removed or
  changed mid-playthrough; ask what changed since that save.
- The faulting module may be an innocent bystander: memory another mod
  corrupted earlier (a stale cache, a bad patch) is only read later. If the
  same module keeps failing on different objects (another race, another form
  each time), suspect what fed it, not the module.
- Files the game and its plugins wrote live in the profile's overwrite folder
  and persist between runs: shader caches (`Data\ShaderCache`, Community
  Shaders), generated INIs and JSON settings. A stale or corrupt cache can crash
  every start. Test by moving `overwrite\Data\ShaderCache` (or the suspect
  file) out of the profile, never by deleting it, and launching again; the
  mod rebuilds its cache. A crash that comes and goes needs several clean runs
  before a change counts as the fix.
- A plugin DLL that reads game data at a fixed address can crash on a garbage
  pointer some starts and not others. Look up the ini setting that guards the
  code path (the plugin's own `.ini`) and turn it off with an override file in
  the profile's overwrite folder, not by editing the mod. Known case: RaceMenu
  `skee64.dll+00B89D4` on 1.6.1179 during DataLoaded, fixed by
  `bAllowAllMorphs=0` in `[FaceGen]` of `SKSE\Plugins\skee64.ini`.
- A crash at exactly the `loom_launch` timeout (process uptime equal to it,
  the crash logger unable to read files in the view) is the test stopping the
  game, not a mod. Tell the user not to play during a timed test.

## 3. No clear culprit: bisect in a copy

Ask first. Create a test profile from the current one
(`loom_profile_create` with `from`), switch to it, disable half of the
suspected mods (`loom_mod_set_enabled`) together with every mod whose plugins
need theirs as masters, and test a start (`loom_launch` with a timeout of
several minutes, `references/doctor.md`). Halve again on the half that still
crashes. The user's own profile stays as it was; switch back and remove the
test profile at the end.

- Never disable the loaders everything else needs (the script extender,
  Address Library, Engine Fixes' preloader): the game then stops early and the
  run proves nothing.
- A run counts only if it got past the point where the crash happened (same
  phase in the extender log, or a duration past the crash time). A quick exit
  right after a run stopped at the timeout usually means the previous game was
  still closing: wait until it is gone and run again.
- Check the baseline (nothing disabled) again when results stop making sense.
- A copied profile copies its overwrite folder too, so the copy inherits any
  bad cache and also changes it with every run. If the copy stops crashing
  while its mod list still matches the original, compare the two overwrite
  folders: the difference is the cause.

## Report

What crashed and when (exit code, duration), the evidence (file and line),
the likely cause and how sure you are, and the next step. Never present a
guess as the cause, never delete crash logs, and launch the game only when the
user asked for it.
