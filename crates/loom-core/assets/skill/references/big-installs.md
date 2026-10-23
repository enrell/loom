# Installing a lot of mods

For "make my game look great", a modlist, or any list of more than a few mods.
The goal is few calls, not many careful ones: Loom already handles builds,
FOMODs, placement and verification.

## The plan

1. **Look once.** `loom_game_info` (runtime), `loom_mods` (what's installed),
   `loom_nexus_status` (downloads ready?), `loom_doctor`. If the user wants the
   game to run well, ask for (or read) the hardware once; don't re-check it.
2. **Choose mods from search results.** One `loom_nexus_search` per mod or
   theme; take ids, names and requirements from the results. Never from memory.
   Prefer well-endorsed mods that support the user's game version. Skip a mod
   that needs a framework you can't provide for this version.
3. **Install in dependency order, in batches**: `loom_nexus_install_many` with
   frameworks first (SKSE plugins, Address Library, MCM, etc.), then content.
   Give each item its `expect` name. Batches of 10 to 20 keep results readable.
   One batch downloads a few archives at a time and installs in list order.
   Keep each batch together.
4. **Read the batch result.** For each mod: `status`, `installed.fomod`
   (`guessed` groups), `warnings`, `installed.contents`. Act only on failures
   and guesses that matter.
5. **Once at the end**: `loom_load_order_sort`, `loom_doctor`, fix each error
   with its `fix` (`references/doctor.md`).
6. **Test once**: `loom_launch` with a `timeout` of several minutes. A game with
   many plugins can take minutes to reach its menu through the virtual file
   system. Read `logs[].findings`: lines about disabled or incompatible plugins
   name the mod to fix. Fix, `loom_doctor`, test again.

## Budget

- At most two attempts to fix any one mod. After that disable it
  (`loom_mod_set_enabled`) or remove its plugin (`loom_load_order_set_active`),
  note why in your final report, and move on. A mod you can't make work is not
  worth more than the rest of the list.
- A failed batch item doesn't need an immediate retry. Collect failures, retry
  once at the end, report what's left.
- Stop and tell the user when the batch says Cloudflare, credentials, or disk
  space: nothing you do in a loop fixes those. `loom_disk_usage` shows whether
  archives are the cause, and `loom_downloads_clean` frees them.
- Never read `config.toml`, or print the Nexus API key or cookies.
- Don't ask questions mid-way if the user said not to. Make the decision, note it
  in the final report, and pick the safer option (the one that keeps the game
  starting).

## Report

End with: what was installed (names), what was skipped or failed and why,
which FOMOD groups were guessed, what `loom_doctor` still says, and the result of
the test start. Short lists, no per-mod narration.
