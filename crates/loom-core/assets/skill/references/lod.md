# Distant LOD, grass cache and cleaning masters (Skyrim SE)

Distant land, objects, trees and grass are generated for the user's load order
by tools that run inside Loom's view. Read each tool's `agent_notes`
(`loom_tools`) too. All of these are interactive: the user clicks in their
window. Tell them what to pick before you start each one.

## Order of the whole job

Install every mod that changes landscape, trees, cities or grass first.
Generated LOD is a snapshot of the load order, so regenerate after changing
those mods.

1. **Grass cache** (optional; needed for grass LOD, and it removes the stutter
   NGIO causes when it builds grass while you play). See below.
2. **Clean the DLC masters.** DynDOLOD refuses to run while Update.esm,
   Dawnguard.esm and HearthFires.esm have deleted references. Run
   `loom_tool_run sseedit` with args `-qac -autoexit -autoload <plugin>` once per
   plugin (Dragonborn.esm too). The cleaned copies land in
   "Generated - SSEEdit", and the game folder is untouched.
3. **xLODGen** (terrain). Enable "xLODGen Resource - SSE Terrain Tamriel" for
   this run only. The user ticks the worldspaces and Terrain LOD (meshes,
   diffuse, normal, bake normal maps). If they also leave object and tree LOD on,
   delete `meshes/terrain/*/Objects` and `textures/terrain/*/Objects` from the
   generated mod afterwards, because DynDOLOD builds those. Then **disable the
   terrain resource**: DynDOLOD stops on `SSE-Terrain-Tamriel.esm`.
4. **TexGen**, with its defaults.
5. **DynDOLOD**, Advanced: tick Candles and FXGlow before the preset, pick a
   preset (Medium is safe), add Ultra trees when a tree mod ships 3D LOD (Happy
   Little Trees add-on), and Grass LOD only after step 1. When it asks, answer
   "Save and Exit".
6. `loom_load_order_sort`, `loom_doctor`. DynDOLOD.esp and Occlusion.esp load
   last; "Generated - DynDOLOD" sits above "Generated - TexGen" and
   "Generated - xLODGen".

Programs that refuse the game folder and the user profile (TexGen, DynDOLOD)
live in Loom's programs folder (`C:\Loom\tools`). TexGen and DynDOLOD write to
their own output folders, and Loom moves that output (or its zip) into the
generated mod after each run.

## Grass cache (No Grass In Objects)

1. In NGIO's `GrassControl.ini` (the overwrite folder, under
   `Data/SKSE/Plugins/`) set `Use-grass-cache = true`.
2. Create an empty `PrecacheGrass.txt` at the root of the profile's overwrite
   folder; that is the game folder as the game sees it.
3. Launch through SKSE. The game walks every cell, writes `Data/Grass/*.cgid`
   and quits. It may close early: launch again until `PrecacheGrass.txt` is
   gone, and stop if a run writes no new files. This takes 30 to 90 minutes with
   dense grass mods; tell the user not to click in the game window.
4. Move the cache into its own mod (`loom_overwrite_to_mod` moves everything, so
   prefer moving only `Data/Grass`) and keep Grass Cache Helper NG enabled.

## When an interactive tool seems stuck

- A tool window waiting for a click looks like a hang: a startup nag (xEdit's
  "Please Read" message), a question, or an error dialog. Take a screenshot to
  see it (on Windows: PowerShell with `System.Drawing` `CopyFromScreen`), then
  tell the user exactly what to click.
- "The view is not empty" means something already runs in the view (the user
  may have started the same tool from the app). Find that process before
  starting another one, and never run two tools at once.
- A command timeout stops Loom's wait but not the tool. Close orphaned tool
  windows before running again.
