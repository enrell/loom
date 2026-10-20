# Running Loom inside WSL

You are inside a WSL distribution. Loom's code is the same everywhere; what
changes is the paths, and the few things only Windows can do.

## Which program to call

| Program | What it is | Use it for |
|---|---|---|
| the MCP tools | the Windows build, started through WSL's interop | everything: the library, mods, load order, Nexus, `doctor`, starting the game |
| `loom` | the Linux build, in `~/.local/bin` (when it is installed) | the same things from a shell, faster than interop |
| `loom.exe` | the Windows build, called by hand | the same as the MCP tools |

All of them read the same library, so they see the same games and the same
mods. If `loom` is not on your PATH, you only have `loom.exe`: call that
instead.

## Paths

- The Windows build takes and returns Windows paths. Convert one before
  handing it over: `wslpath -w /mnt/c/Games/Skyrim` gives `C:\Games\Skyrim`.
- The Linux build answers with Linux paths: `/mnt/c/Users/me/AppData/Local/Loom`.
- The library is the Windows one (`%LOCALAPPDATA%\Loom`). The game's folder
  is stored as a Windows path; the Linux build translates it to
  `/mnt/<drive>/...` for you.
- A path that is not on a mounted drive (say `/home/me/mods`) has no Windows
  equivalent: the Windows build cannot reach it.

## What needs the Windows side

- **Starting the game.** The virtual file system is a Windows driver (WinFsp).
  `loom.exe launch <game>` (or the `loom_launch` tool) mounts the mods and
  starts the game.
- **Modding tools** (xTranslator, xEdit, BodySlide) are Windows programs:
  `loom.exe tool run <game> <tool>` runs them, with Windows paths.
- **Everything else** — installing mods, the load order, the doctor, Nexus
  downloads, profiles — works from either side.

## When a tool call fails

If a call says the game is missing, check the path: `loom.exe game info
<game>` prints the Windows folder, `loom game info <game>` the Linux one.
They must be the same folder seen from two sides.
