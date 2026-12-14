# Command line

Everything the MCP tools do is available as `loom <command>`. Add `--json` for
machine-readable output; `--home <dir>` or `LOOM_HOME` selects another library.
`loom --help` and `loom <command> --help` list everything.

| Command | Does |
|---|---|
| `loom game list / add / remove / set-path / info <game>` | games |
| `loom market search / install` | marketplace plugins |
| `loom plugin add / remove / list / verify / check` | game support plugins |
| `loom mod list / install / remove / enable / disable / move / rename / conflicts <game>` | mods |
| `loom mod install <game> <archive> [--choice "Option"]… [--no-fomod]` | install; `--choice` answers a FOMOD installer |
| `loom mod fomod <game> <archive> / --mod <name> [--choice …]` | a FOMOD installer's questions and the answers that would be used |
| `loom mod reinstall <game> <name> [--choice …]` | install again from the archive, keeping the mod's place |
| `loom mod files <game> <name> [--filter *.dll]` | the files of an installed mod |
| `loom order list / enable / disable / move / sort / deploy <game>` | plugin load order |
| `loom doctor <game>` | problems with fixes |
| `loom profile list / new / switch / remove <game>` | profiles |
| `loom nexus status / search / info / files / download` | Nexus Mods (`download --expect "Name" --choice …`) |
| `loom nexus search <game> [text] [--category <name>] [--language <name>] [--min-downloads N] [--min-endorsements N] [--updated <days>] [--updates] [--sort endorsements\|relevance\|downloads\|updated\|created\|name] [--no-adult]` | search the game's mods; the filters are the ones the Nexus Mods website offers |
| `loom nexus login [--timeout secs] [--browser <exe>] [--keep-open] [--force]` | sign in on a real browser and save the session. A saved account refreshes Cloudflare's clearance instead; the password form opens only if that account is signed out. `--force` opens the form anyway |
| `loom nexus renew [--timeout secs] [--browser <exe>] [--keep-open]` | new Cloudflare clearance from the saved account. No password form. A check in the guest window is a click, not a password |
| `loom nexus install-many <game> <list.json>` | install several mods from `[{"mod_id": 266, "expect": "Name"}, …]` |
| `loom downloads list / clean <game>` | archives in the downloads folder; free the space |
| `loom nxm <link>` | download an `nxm://` link |
| `loom tool list / run <game>` | companion tools |
| `loom overwrite to-mod <game> <name>` | keep generated files as a mod |
| `loom scenes list <game> [--tag t] / apply <game> <id> / clear <game>` | scene catalog: list, start a new game at an entry, back to normal |
| `loom launch <game> [--exe id] [--mode mount\|hook] [--timeout secs] [-- args]` | start the game; with `--timeout`, stop it and report the logs |
| `loom config get / set` | settings (nexus_api_key, nexus_cookies, openvfs_dir, launch_mode, marketplace, tool_paths, catalog_dirs) |
| `loom agents list / setup [--all] [--in windows\|wsl\|<distro>] / remove / skill <dir>` | connect AI agents on Windows and in WSL; export this skill |
| `loom mcp` | MCP server on stdio |

`loom agents setup` connects Claude Code, Claude Desktop, Codex CLI, Cursor, VS Code
(Copilot), OpenCode, Gemini CLI, Antigravity CLI (`agy`), Grok CLI, Pi, MiniMax Code
and DeepSeek Harness, on Windows and in each WSL distribution where they are installed.

The workflows in the other references apply unchanged; only the syntax differs.
