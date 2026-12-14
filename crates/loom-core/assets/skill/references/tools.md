# Tools and launching

## Tools (translators, editors, generators)

`loom_tools` lists the tools a game's plugin declares and whether each is
installed. `loom_tool_run` starts one inside the game's virtual view, so it sees
the modded game; whatever it writes becomes the "Generated - <tool>" mod. Read
each tool's `agent_notes` before running it.

Typical tools: SSE Auto Translator, xEdit (merged patches), BodySlide (built
meshes), Pandora/Nemesis (animations). Rebuild generated output after adding or
removing the mods it depends on, and keep the generated mod enabled.

Installing a tool: most come from Nexus like any mod (BodySlide, Pandora). A
tool that refuses to run from inside the game folder (DynDOLOD and its TexGen)
is installed into Loom's programs folder (`C:\Loom\tools` on Windows; DynDOLOD
also refuses folders under the user profile) instead of as a mod: the install
result has `tool_dir` and no mod appears. Loom always searches that folder; a
tool from outside Nexus can be unpacked there too. TexGen and DynDOLOD write to
their own output folders; after each run Loom moves that output (or its zip)
into the tool's "Generated - <tool>" mod.

### Translating a modlist (e.g. Skyrim with SSE Auto Translator)

Run the translator, let it match every installed mod with its published
translation, keep the generated mod above the mods it translates (index 0 is
safest), then run the doctor loop. Translation mods downloaded from Nexus should
sit directly above the mod they translate.

## Launching

Only when the user asked to play. `loom_launch` starts the game with the active
profile's mods projected by the VFS.

- Games with a script extender (SKSE, F4SE, SFSE) must be started through it,
  otherwise its plugins (DLL mods, Engine Fixes preloader) never load. Read the
  executable ids in `loom_game_info` and pass the extender's id (CLI:
  `loom launch skyrimse --exe skse`). The default exe starts the vanilla game.
- Launch modes: `mount` (WinFsp on Windows, FUSE on Linux) or `hook` (openvfs
  injection, Windows only); the default works for most setups.
- `loom_launch` waits for the program and for everything it started from the
  virtual view, so a launcher that exits after starting the game (SKSE's
  loader) works. With `timeout` (seconds) it stops the game and returns, and the
  result lists the logs written during the run with the problem lines
  (`references/doctor.md`, "Testing a start"). Do this to test a setup; it
  needs the user to have asked for the test or to play.
- After a launch, files the game wrote are in the profile's overwrite folder
  (`references/other-modifications.md`).
