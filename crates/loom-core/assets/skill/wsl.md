- **You are inside WSL.** Loom runs on the Windows side of this PC and is
  reached through WSL's interop: it takes and returns Windows paths
  (`C:\Users\...`). Convert a Linux path with `wslpath -w` before passing it
  to a tool, and don't expect `/mnt/c/...` back. Read `references/wsl.md`
  before starting the game or running a modding tool.
