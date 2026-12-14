//! AI coding agents: detection, and registering Loom's MCP server and skill
//! in their configuration.
//!
//! Each agent keeps its MCP servers in its own file and format; Loom merges
//! its entry in (keeping everything else, backing the file up once as
//! `<file>.loom-backup`) and never rewrites a file it can't parse. Agents
//! that read [Agent Skills](https://agentskills.io) also get the Loom skill
//! (`SKILL.md`), which teaches the repair loop and the conventions.
//!
//! Paths come from an [`AgentEnv`], so tests run against a fake home.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::error::{Context, Error, Result};
use crate::fsx;

mod dsh;

/// The Loom skill, shared by every agent that reads skills.
pub const SKILL: &str = include_str!("../assets/skill/SKILL.md");

/// The rules that only apply inside WSL, where the paths and the programs
/// differ. They replace the `{{WSL}}` mark in [`SKILL`].
const WSL_RULES: &str = include_str!("../assets/skill/wsl.md");

/// Every file of the skill folder, relative to `<skills>/loom/`.
const SKILL_FILES: &[(&str, &str)] = &[
    ("SKILL.md", SKILL),
    ("references/mods.md", include_str!("../assets/skill/references/mods.md")),
    ("references/doctor.md", include_str!("../assets/skill/references/doctor.md")),
    ("references/plugins.md", include_str!("../assets/skill/references/plugins.md")),
    ("references/tools.md", include_str!("../assets/skill/references/tools.md")),
    ("references/lod.md", include_str!("../assets/skill/references/lod.md")),
    ("references/crashes.md", include_str!("../assets/skill/references/crashes.md")),
    ("references/cli.md", include_str!("../assets/skill/references/cli.md")),
    ("references/fomod.md", include_str!("../assets/skill/references/fomod.md")),
    ("references/big-installs.md", include_str!("../assets/skill/references/big-installs.md")),
    ("references/other-modifications.md", include_str!("../assets/skill/references/other-modifications.md")),
];

/// The files that only a WSL agent gets.
const WSL_SKILL_FILES: &[(&str, &str)] = &[("references/wsl.md", include_str!("../assets/skill/references/wsl.md"))];

/// The rules for Loom running natively on Linux (games under Proton). They
/// replace the `{{WSL}}` mark there.
const LINUX_RULES: &str = include_str!("../assets/skill/linux.md");

/// The files that only an agent on Linux gets.
const LINUX_SKILL_FILES: &[(&str, &str)] =
    &[("references/linux.md", include_str!("../assets/skill/references/linux.md"))];

/// Writes the skill folder into `dir` (replacing what was there) and returns
/// `SKILL.md`'s path. Inside WSL the skill says so: the paths, the programs
/// and what needs the Windows side are different there.
fn write_skill(dir: &Path, wsl: bool) -> Result<PathBuf> {
    if dir.is_dir() {
        std::fs::remove_dir_all(dir).ctx(|| format!("replacing {}", dir.display()))?;
    }
    let linux = !wsl && crate::library::native_linux();
    let rules = if wsl {
        WSL_RULES
    } else if linux {
        LINUX_RULES
    } else {
        ""
    };
    let text = SKILL.replace("{{WSL}}", rules);
    for (rel, body) in SKILL_FILES {
        let body = if *rel == "SKILL.md" { text.as_str() } else { *body };
        let p = dir.join(rel);
        fsx::write_atomic(&p, body.as_bytes()).ctx(|| format!("writing {}", p.display()))?;
    }
    let extra: &[(&str, &str)] = if wsl {
        WSL_SKILL_FILES
    } else if linux {
        LINUX_SKILL_FILES
    } else {
        &[]
    };
    for (rel, body) in extra {
        let p = dir.join(rel);
        fsx::write_atomic(&p, body.as_bytes()).ctx(|| format!("writing {}", p.display()))?;
    }
    Ok(dir.join("SKILL.md"))
}

/// MCP server name in agents' configs.
pub const SERVER: &str = "loom";

/// The program that serves MCP here. Inside WSL that is the Windows build,
/// when it is installed: it is the one that can start the game (the virtual
/// file system is a Windows driver). Otherwise it is the running program.
pub fn mcp_exe(running: &Path) -> PathBuf {
    if crate::wsl::inside()
        && let Some(win) = std::env::var_os("PATH")
            .and_then(|p| std::env::split_paths(&p).map(|d| d.join("loom.exe")).find(|p| p.is_file()))
    {
        return win;
    }
    running.to_path_buf()
}

/// Where agents keep their files: one environment per place agents run (this
/// machine, and each WSL distribution on Windows).
#[derive(Debug, Clone)]
pub struct AgentEnv {
    /// What to call this place (`Windows`, `WSL: archlinux`).
    pub label: String,
    /// The WSL distribution this is, when it is one. Its files are reached
    /// through `\\wsl.localhost\<distro>`, and Loom stays a Windows program the
    /// agent starts through WSL's interop.
    pub wsl: Option<String>,
    /// The user's home folder (`~`).
    pub home: PathBuf,
    /// `%APPDATA%` (roaming); empty in WSL.
    pub appdata: PathBuf,
    /// Folders searched for agent executables (`PATH`); empty in WSL.
    pub path: Vec<PathBuf>,
    /// Run external programs (an agent's own CLI, `wsl.exe`); off in tests.
    pub use_cli: bool,
    /// This place is inside a WSL distribution: the Linux program running in
    /// one, rather than a distribution seen from Windows.
    pub inside_wsl: bool,
}

impl AgentEnv {
    /// This machine.
    pub fn system() -> Self {
        let label = match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "macOS",
            // A Linux program inside WSL is really on the Windows PC.
            _ if crate::wsl::inside() => "WSL",
            _ => "Linux",
        };
        Self {
            label: label.into(),
            wsl: None,
            home: dirs::home_dir().unwrap_or_default(),
            appdata: dirs::data_dir().unwrap_or_default(),
            path: std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default(),
            use_cli: true,
            inside_wsl: crate::wsl::inside(),
        }
    }

    /// An isolated environment rooted at `root` (tests, previews).
    pub fn sandbox(root: &Path) -> Self {
        Self {
            label: "sandbox".into(),
            wsl: None,
            home: root.join("home"),
            appdata: root.join("appdata"),
            path: vec![root.join("bin")],
            use_cli: false,
            inside_wsl: false,
        }
    }

    /// A WSL distribution whose home is `home` (a path this program can reach).
    pub fn wsl_distro(distro: &str, home: PathBuf, use_cli: bool) -> Self {
        Self {
            label: format!("WSL: {distro}"),
            wsl: Some(distro.to_owned()),
            home,
            appdata: PathBuf::new(),
            path: Vec::new(),
            use_cli,
            inside_wsl: true,
        }
    }

    /// An executable named `name` on `path` (`.exe`, `.cmd`, `.bat` or bare).
    fn which(&self, name: &str) -> Option<PathBuf> {
        self.path.iter().find_map(|d| {
            ["exe", "cmd", "bat", ""]
                .iter()
                .map(|ext| if ext.is_empty() { d.join(name) } else { d.join(format!("{name}.{ext}")) })
                .find(|p| p.is_file())
        })
    }

    /// The agent's own CLI, if it can be started here. In WSL that is a
    /// Linux program, started through `wsl.exe`.
    fn cli(&self, name: &str) -> Option<Cli> {
        match &self.wsl {
            None => self.which(name).map(Cli::Local),
            Some(distro) => {
                if !self.use_cli {
                    return None;
                }
                // The distribution's own PATH first.
                if let Some(program) = wsl_which(distro, name) {
                    return Some(Cli::Wsl { distro: distro.clone(), program });
                }
                // Then the places a tool manager puts them: the PATH of a
                // program started from Windows doesn't have them.
                let home = self.linux_home()?;
                for dir in ["/.local/share/mise/shims", "/.local/bin", "/.bun/bin", "/usr/local/bin", "/usr/bin"] {
                    let file = dir.trim_start_matches('/');
                    if fsx::is_file_or_link(&self.home.join(file).join(name)) {
                        let program = format!("{home}{dir}/{name}");
                        return Some(Cli::Wsl { distro: distro.clone(), program });
                    }
                }
                None
            }
        }
    }

    /// This place's home folder, as the distribution sees it (`/home/me`).
    fn linux_home(&self) -> Option<String> {
        let distro = self.wsl.as_ref()?;
        let text = self.home.to_string_lossy();
        for root in [format!(r"\\wsl.localhost\{distro}"), format!(r"\\wsl$\{distro}")] {
            if let Some(rest) = text.strip_prefix(&root) {
                let rest = rest.trim_start_matches(['\\', '/']).replace('\\', "/");
                return Some(format!("/{rest}"));
            }
        }
        None
    }

    /// Whether this place is inside WSL: a distribution seen from Windows, or
    /// the Linux program running inside one.
    pub fn is_wsl(&self) -> bool {
        self.wsl.is_some() || self.inside_wsl
    }

    /// Whether `name` matches this place: `windows`, `wsl` (any distro) or a
    /// distribution's name. Case-insensitive.
    pub fn is_called(&self, name: &str) -> bool {
        let n = name.trim().to_lowercase();
        n == self.label.to_lowercase()
            || match &self.wsl {
                Some(d) => n == "wsl" || n == d.to_lowercase(),
                None => n == std::env::consts::OS || n == "windows" && cfg!(windows),
            }
    }

    /// The command as this place has to run it. Inside WSL the Windows
    /// `loom.exe` is started through interop: its path becomes a Linux path
    /// and the library folder, which can't travel in an environment variable,
    /// becomes `--home`.
    fn adapt(&self, mcp: &McpCommand) -> McpCommand {
        if !self.is_wsl() {
            return mcp.clone();
        }
        let win = mcp.command.display().to_string();
        // A Windows program needs a Windows path for the library; a Linux one
        // needs a Linux path.
        let windows_program = win.to_ascii_lowercase().ends_with(".exe");
        let mut args = Vec::new();
        for (k, v) in &mcp.env {
            if k == "LOOM_HOME" {
                let v = if windows_program {
                    crate::wsl::to_windows(Path::new(v)).display().to_string()
                } else {
                    v.clone()
                };
                args.extend(["--home".to_owned(), v]);
            }
        }
        args.extend(mcp.args.iter().cloned());
        let env = mcp.env.iter().filter(|(k, _)| k != "LOOM_HOME").cloned().collect();
        let command = match &self.wsl {
            Some(distro) if self.use_cli => wsl_path(distro, &win).unwrap_or_else(|| mnt_path(&win)).into(),
            _ => mnt_path(&win).into(),
        };
        McpCommand { command, args, env }
    }
}

/// `C:\Users\me\loom.exe` → `/mnt/c/Users/me/loom.exe` (WSL's default mount).
fn mnt_path(win: &str) -> String {
    let b = win.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') {
        format!("/mnt/{}/{}", (b[0] as char).to_ascii_lowercase(), win[3..].replace('\\', "/"))
    } else {
        win.replace('\\', "/")
    }
}

/// A program that can be started in one place.
#[derive(Debug, Clone)]
enum Cli {
    /// A program on this machine.
    Local(PathBuf),
    /// A program in a WSL distribution, started through `wsl.exe`.
    Wsl { distro: String, program: String },
}

impl Cli {
    /// How to name this program in a message.
    fn describe(&self) -> String {
        match self {
            Cli::Local(exe) => exe.display().to_string(),
            Cli::Wsl { distro, program } => format!("{program} (WSL: {distro})"),
        }
    }
}

/// The path of `name` in a WSL distribution, as the distribution sees it
/// (`command -v` in its shell).
#[cfg(windows)]
fn wsl_which(distro: &str, name: &str) -> Option<String> {
    let out = run_wsl(&["-d", distro, "--exec", "sh", "-c", &format!("command -v {name}")])?;
    let p = out.trim();
    (!p.is_empty() && p.starts_with('/')).then(|| p.to_owned())
}

#[cfg(not(windows))]
fn wsl_which(_distro: &str, _name: &str) -> Option<String> {
    None
}

/// What `wsl.exe` prints: UTF-16 for its own messages and lists, bytes of the
/// Linux program for `--exec`.
#[cfg(any(windows, test))]
fn decode_wsl(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes.contains(&0) {
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        String::from_utf16_lossy(&units).trim_start_matches('\u{feff}').to_owned()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

#[cfg(windows)]
fn run_wsl(args: &[&str]) -> Option<String> {
    use std::os::windows::process::CommandExt;
    // CREATE_NO_WINDOW: no console flashing when called from the desktop app.
    let out = Command::new("wsl.exe").args(args).creation_flags(0x0800_0000).output().ok()?;
    out.status.success().then(|| decode_wsl(&out.stdout))
}

/// The path of a Windows file as the distribution sees it (`wslpath -u`).
#[cfg(windows)]
fn wsl_path(distro: &str, win: &str) -> Option<String> {
    let out = run_wsl(&["-d", distro, "--exec", "wslpath", "-u", win])?;
    let p = out.trim();
    (!p.is_empty()).then(|| p.to_owned())
}

#[cfg(not(windows))]
fn wsl_path(_distro: &str, _win: &str) -> Option<String> {
    None
}

/// The WSL distributions on this PC, each as an environment whose home is
/// reachable from Windows. Starting a stopped distribution to read its home
/// is what `wsl.exe` does; Docker's helper distributions are skipped.
#[cfg(windows)]
pub fn wsl_distros() -> Vec<AgentEnv> {
    let Some(list) = run_wsl(&["-l", "-q"]) else { return Vec::new() };
    let mut out = Vec::new();
    for name in list.lines().map(|l| l.trim().trim_start_matches('\u{feff}')).filter(|l| !l.is_empty()) {
        if name.starts_with("docker-desktop") {
            continue;
        }
        let Some(home) = run_wsl(&["-d", name, "--exec", "printenv", "HOME"]) else { continue };
        let home = home.trim().to_owned();
        if !home.starts_with('/') {
            continue;
        }
        let rel = home.trim_start_matches('/').replace('/', "\\");
        // `\\wsl.localhost` on current Windows, `\\wsl$` on older builds.
        let root =
            [format!(r"\\wsl.localhost\{name}"), format!(r"\\wsl$\{name}")].into_iter().find(|r| Path::new(r).is_dir());
        if let Some(root) = root {
            out.push(AgentEnv::wsl_distro(name, PathBuf::from(root).join(rel), true));
        }
    }
    out
}

#[cfg(not(windows))]
pub fn wsl_distros() -> Vec<AgentEnv> {
    Vec::new()
}

/// This machine and, on Windows, every WSL distribution, narrowed to the ones
/// called `only` (see [`AgentEnv::is_called`]) when given.
pub fn environments(only: Option<&str>) -> Result<Vec<AgentEnv>> {
    let mut envs = vec![AgentEnv::system()];
    let wants_wsl = only.is_none_or(|o| !AgentEnv::system().is_called(o));
    if wants_wsl {
        envs.extend(wsl_distros());
    }
    if let Some(o) = only {
        envs.retain(|e| e.is_called(o));
        if envs.is_empty() {
            return Err(Error::invalid(format!(
                "no place called {o:?}: use windows, wsl, or the name of a WSL distribution (`wsl -l`)"
            )));
        }
    }
    Ok(envs)
}

/// How Loom's MCP server is started: `command args…` (+ env).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct McpCommand {
    pub command: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl McpCommand {
    /// `<exe> mcp`, passing `LOOM_HOME` along when the library isn't the default.
    pub fn for_exe(exe: PathBuf, home: &Path) -> Self {
        let env = if home == crate::paths::default_home() && std::env::var_os("LOOM_HOME").is_none() {
            Vec::new()
        } else {
            vec![("LOOM_HOME".into(), home.display().to_string())]
        };
        Self { command: exe, args: vec!["mcp".into()], env }
    }

    fn env_json(&self) -> Option<Value> {
        (!self.env.is_empty()).then(|| Value::Object(self.env.iter().map(|(k, v)| (k.clone(), json!(v))).collect()))
    }
}

/// The config format an agent uses for MCP servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    /// `{ "mcpServers": { name: { command, args, env } } }` (Claude, Cursor, Gemini, Pi).
    McpServers,
    /// `{ "servers": { name: { type: "stdio", command, args, env } } }` (VS Code).
    VsCode,
    /// `{ "mcp": { name: { type: "local", command: [..], environment, enabled } } }` (OpenCode).
    OpenCode,
    /// `[mcp_servers.<name>] command, args, env` (Codex, Grok).
    CodexToml,
    /// `{ "$schema": …, "mcpServers": { name: { type: "stdio", command, args, env } } }`
    /// (MiniMax Code), whose schema allows no other keys.
    AgentPlugins,
    /// A YAML patch list (DeepSeek Harness), where an MCP server is a plugin
    /// entry of the harness' own MCP client.
    Dsh,
}

/// The schema MiniMax Code's `mcp.json` declares.
const MCP_SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json";

struct Spec {
    id: &'static str,
    name: &'static str,
    /// Executable names that mean "installed".
    exes: &'static [&'static str],
    /// Folders (relative to home / appdata) that mean "installed".
    home_dirs: &'static [&'static str],
    /// Files (relative to home) that mean "installed", when the agent's folder
    /// is shared with another agent.
    home_files: &'static [&'static str],
    appdata_dirs: &'static [&'static str],
    format: Format,
    /// Config file, relative to home (`~`) or appdata (`%APPDATA%`).
    config: Base,
    /// Skills folder, relative to home, for agents that read skills.
    skills: Option<&'static str>,
    homepage: &'static str,
    install: &'static str,
}

#[derive(Debug, Clone, Copy)]
enum Base {
    Home(&'static str),
    AppData(&'static str),
}

const AGENTS: &[Spec] = &[
    Spec {
        id: "claude-code",
        name: "Claude Code",
        exes: &["claude"],
        home_dirs: &[".claude"],
        home_files: &[],
        appdata_dirs: &[],
        format: Format::McpServers,
        config: Base::Home(".claude.json"),
        skills: Some(".claude/skills"),
        homepage: "https://claude.com/claude-code",
        install: "npm install -g @anthropic-ai/claude-code",
    },
    Spec {
        id: "claude-desktop",
        name: "Claude Desktop",
        exes: &[],
        home_dirs: &[],
        home_files: &[],
        appdata_dirs: &["Claude"],
        format: Format::McpServers,
        config: Base::AppData("Claude/claude_desktop_config.json"),
        skills: None,
        homepage: "https://claude.ai/download",
        install: "winget install Anthropic.Claude",
    },
    Spec {
        id: "codex",
        name: "Codex CLI",
        exes: &["codex"],
        home_dirs: &[".codex"],
        home_files: &[],
        appdata_dirs: &[],
        format: Format::CodexToml,
        config: Base::Home(".codex/config.toml"),
        skills: Some(".codex/skills"),
        homepage: "https://developers.openai.com/codex/cli",
        install: "npm install -g @openai/codex",
    },
    Spec {
        id: "cursor",
        name: "Cursor",
        exes: &["cursor"],
        home_dirs: &[".cursor"],
        home_files: &[],
        appdata_dirs: &["Cursor"],
        format: Format::McpServers,
        config: Base::Home(".cursor/mcp.json"),
        skills: None,
        homepage: "https://cursor.com/download",
        install: "winget install Anysphere.Cursor",
    },
    Spec {
        id: "vscode",
        name: "VS Code (Copilot)",
        exes: &["code"],
        home_dirs: &[".vscode"],
        home_files: &[],
        appdata_dirs: &["Code"],
        format: Format::VsCode,
        config: Base::AppData("Code/User/mcp.json"),
        skills: None,
        homepage: "https://code.visualstudio.com",
        install: "winget install Microsoft.VisualStudioCode",
    },
    Spec {
        id: "opencode",
        name: "OpenCode",
        exes: &["opencode"],
        home_dirs: &[".config/opencode"],
        home_files: &[],
        appdata_dirs: &[],
        format: Format::OpenCode,
        config: Base::Home(".config/opencode/opencode.json"),
        skills: Some(".config/opencode/skills"),
        homepage: "https://opencode.ai",
        install: "npm install -g opencode-ai",
    },
    Spec {
        id: "gemini",
        name: "Gemini CLI",
        exes: &["gemini"],
        // `.gemini` alone isn't proof: Antigravity CLI lives there too.
        home_dirs: &[],
        home_files: &[".gemini/settings.json"],
        appdata_dirs: &[],
        format: Format::McpServers,
        config: Base::Home(".gemini/settings.json"),
        skills: None,
        homepage: "https://github.com/google-gemini/gemini-cli",
        install: "npm install -g @google/gemini-cli",
    },
    Spec {
        id: "agy",
        name: "Antigravity CLI (agy)",
        exes: &["agy"],
        // `.gemini/antigravity-cli`, not `.gemini`: that one is Gemini CLI's.
        home_dirs: &[".gemini/antigravity-cli"],
        home_files: &[],
        appdata_dirs: &[],
        format: Format::McpServers,
        config: Base::Home(".gemini/config/mcp_config.json"),
        skills: Some(".gemini/config/skills"),
        homepage: "https://antigravity.google",
        install: "irm https://antigravity.google/cli/install.ps1 | iex",
    },
    Spec {
        id: "grok",
        name: "Grok CLI",
        exes: &["grok"],
        home_dirs: &[".grok"],
        home_files: &[],
        appdata_dirs: &[],
        format: Format::CodexToml,
        config: Base::Home(".grok/config.toml"),
        skills: Some(".grok/skills"),
        homepage: "https://x.ai/cli",
        install: "irm https://x.ai/cli/install.ps1 | iex",
    },
    Spec {
        id: "pi",
        name: "Pi",
        exes: &["pi"],
        home_dirs: &[".pi"],
        home_files: &[],
        appdata_dirs: &[],
        format: Format::McpServers,
        config: Base::Home(".pi/agent/mcp.json"),
        skills: Some(".pi/agent/skills"),
        homepage: "https://pi.dev",
        install: "npm install -g --ignore-scripts @earendil-works/pi-coding-agent",
    },
    Spec {
        id: "mcode",
        name: "MiniMax Code",
        exes: &["mcode"],
        home_dirs: &[".minimax"],
        home_files: &[],
        appdata_dirs: &[],
        format: Format::AgentPlugins,
        config: Base::Home(".minimax/mcp.json"),
        skills: Some(".minimax/skills"),
        homepage: "https://agent.minimax.io",
        install: "npm install -g @minimax-ai/code --allow-scripts=@minimax-ai/code,better-sqlite3",
    },
    Spec {
        id: "dsh",
        name: "DeepSeek Harness",
        exes: &["dsh"],
        home_dirs: &[".dsh"],
        home_files: &[],
        appdata_dirs: &[],
        format: Format::Dsh,
        config: Base::Home(".dsh/cordis.patch.yml"),
        skills: Some(".dsh/skills"),
        homepage: "https://deepseek.com/harness",
        install: "npm install -g @deepseek-ai/dsh",
    },
];

/// An agent and how Loom is wired into it.
#[derive(Debug, Clone, Serialize)]
pub struct AgentStatus {
    /// Where it runs: `Windows`, `WSL: archlinux`.
    pub location: String,
    pub id: &'static str,
    pub name: &'static str,
    /// The agent is installed on this machine.
    pub installed: bool,
    /// Loom's MCP server is registered in the agent's config.
    pub mcp: bool,
    /// The Loom skill is installed (`None`: the agent doesn't read skills).
    pub skill: Option<bool>,
    pub config_path: PathBuf,
    pub homepage: &'static str,
    /// Command that installs the agent.
    pub install: &'static str,
}

/// What [`setup`] did for one agent.
#[derive(Debug, Clone, Serialize)]
pub struct SetupReport {
    pub location: String,
    pub id: &'static str,
    pub config_path: PathBuf,
    pub skill_path: Option<PathBuf>,
    /// The agent's own CLI did the registration.
    pub via_cli: bool,
    /// Original config saved here before Loom changed it (first time only).
    pub backup: Option<PathBuf>,
}

fn spec(id: &str) -> Result<&'static Spec> {
    AGENTS.iter().find(|a| a.id == id).ok_or_else(|| {
        Error::invalid(format!(
            "unknown agent {id:?} (one of: {})",
            AGENTS.iter().map(|a| a.id).collect::<Vec<_>>().join(", ")
        ))
    })
}

fn config_path(env: &AgentEnv, s: &Spec) -> PathBuf {
    match s.config {
        Base::Home(rel) => crate::paths::join_rel(&env.home, rel),
        Base::AppData(rel) => crate::paths::join_rel(&env.appdata, rel),
    }
}

fn skill_path(env: &AgentEnv, s: &Spec) -> Option<PathBuf> {
    s.skills.map(|rel| crate::paths::join_rel(&env.home, rel).join(SERVER).join("SKILL.md"))
}

fn installed(env: &AgentEnv, s: &Spec) -> bool {
    s.exes.iter().any(|e| env.which(e).is_some())
        || s.home_dirs.iter().any(|d| crate::paths::join_rel(&env.home, d).is_dir())
        || s.home_files.iter().any(|f| crate::paths::join_rel(&env.home, f).is_file())
        || !env.appdata.as_os_str().is_empty()
            && s.appdata_dirs.iter().any(|d| crate::paths::join_rel(&env.appdata, d).is_dir())
}

/// Every known agent, installed or not.
pub fn list(env: &AgentEnv) -> Vec<AgentStatus> {
    AGENTS
        .iter()
        // Desktop apps keep their config in %APPDATA%: there is none in WSL.
        .filter(|s| env.wsl.is_none() || !matches!(s.config, Base::AppData(_)))
        .map(|s| {
            let config = config_path(env, s);
            AgentStatus {
                location: env.label.clone(),
                id: s.id,
                name: s.name,
                installed: installed(env, s),
                mcp: is_registered(&config, s.format),
                skill: skill_path(env, s).map(|p| p.is_file()),
                config_path: config,
                homepage: s.homepage,
                install: s.install,
            }
        })
        .collect()
}

/// Registers Loom's MCP server (and skill) in one agent.
pub fn setup(env: &AgentEnv, id: &str, mcp: &McpCommand) -> Result<SetupReport> {
    let s = spec(id)?;
    let mcp = &env.adapt(mcp);
    let config = config_path(env, s);
    let mut via_cli = false;
    let mut backup = None;
    if s.id == "claude-code"
        && env.use_cli
        && let Some(claude) = env.cli("claude")
    {
        claude_cli(&claude, mcp)?;
        via_cli = true;
    }
    if !via_cli {
        backup = backup_once(&config)?;
        match s.format {
            Format::CodexToml => edit_toml(&config, |doc| set_codex(doc, mcp))?,
            Format::Dsh => dsh::write(&config, mcp)?,
            f => edit_json(&config, |root| set_json(root, f, mcp))?,
        }
    }
    let skill = skill_path(env, s);
    if let Some(dir) = skill.as_deref().and_then(Path::parent) {
        write_skill(dir, env.is_wsl())?;
    }
    Ok(SetupReport { location: env.label.clone(), id: s.id, config_path: config, skill_path: skill, via_cli, backup })
}

/// Removes Loom's MCP server and skill from one agent.
pub fn remove(env: &AgentEnv, id: &str) -> Result<()> {
    let s = spec(id)?;
    let config = config_path(env, s);
    if s.id == "claude-code"
        && env.use_cli
        && let Some(claude) = env.cli("claude")
    {
        let _ = run_cli(&claude, &["mcp", "remove", SERVER, "-s", "user"]);
    }
    if config.is_file() && is_registered(&config, s.format) {
        match s.format {
            Format::Dsh => {
                dsh::remove(&config)?;
            }
            Format::CodexToml => edit_toml(&config, |doc| {
                if let Some(t) = doc.get_mut("mcp_servers").and_then(|t| t.as_table_like_mut()) {
                    t.remove(SERVER);
                }
            })?,
            Format::OpenCode => edit_json(&config, |root| {
                if let Some(mcp) = root.get_mut("mcp").and_then(Value::as_object_mut) {
                    mcp.remove(SERVER);
                    if let Some(servers) = mcp.get_mut("servers").and_then(Value::as_object_mut) {
                        servers.remove(SERVER);
                    }
                }
            })?,
            f => edit_json(&config, |root| {
                if let Some(m) = root.get_mut(json_key(f)).and_then(Value::as_object_mut) {
                    m.remove(SERVER);
                }
            })?,
        }
    }
    if let Some(p) = skill_path(env, s)
        && let Some(dir) = p.parent()
        && dir.is_dir()
    {
        std::fs::remove_dir_all(dir).ctx(|| format!("removing {}", dir.display()))?;
    }
    Ok(())
}

/// Writes the Loom skill folder (`<dir>/loom/SKILL.md` and `references/`) for
/// agents Loom doesn't configure itself (e.g. to upload to Claude Desktop).
/// Inside WSL the skill says so.
pub fn export_skill(dir: &Path, wsl: bool) -> Result<PathBuf> {
    write_skill(&dir.join(SERVER), wsl)
}

// ---------------------------------------------------------------- formats

fn json_key(f: Format) -> &'static str {
    match f {
        Format::McpServers | Format::AgentPlugins => "mcpServers",
        Format::VsCode => "servers",
        Format::OpenCode => "mcp",
        Format::CodexToml | Format::Dsh => unreachable!("not JSON"),
    }
}

/// OpenCode keeps its servers under `mcp.servers`; older configs (and older
/// OpenCode versions) list them directly under `mcp`, which is still read but
/// deprecated. Loom follows the shape the file already uses, so it never
/// mixes the two in one config.
fn opencode_servers(root: &mut Map<String, Value>) -> &mut Map<String, Value> {
    let mcp = root.entry("mcp").or_insert_with(|| json!({}));
    if !mcp.is_object() {
        *mcp = json!({});
    }
    let mcp = mcp.as_object_mut().expect("object");
    let legacy = mcp.keys().filter(|k| k.as_str() != "servers").any(|k| looks_like_server(&mcp[k]));
    if legacy {
        return mcp;
    }
    let servers = mcp.entry("servers").or_insert_with(|| json!({}));
    if !servers.is_object() {
        *servers = json!({});
    }
    servers.as_object_mut().expect("object")
}

/// Whether a value under `mcp` is a server (rather than a setting like
/// `timeout`).
fn looks_like_server(v: &Value) -> bool {
    v.as_object().is_some_and(|o| o.contains_key("type") || o.contains_key("command") || o.contains_key("url"))
}

fn set_json(root: &mut Map<String, Value>, f: Format, m: &McpCommand) {
    let cmd = m.command.display().to_string();
    let mut entry = match f {
        Format::McpServers => json!({ "command": cmd, "args": m.args }),
        Format::VsCode | Format::AgentPlugins => json!({ "type": "stdio", "command": cmd, "args": m.args }),
        Format::OpenCode => {
            let mut command = vec![json!(cmd)];
            command.extend(m.args.iter().map(|a| json!(a)));
            json!({ "type": "local", "command": command, "enabled": true })
        }
        Format::CodexToml | Format::Dsh => unreachable!("not JSON"),
    };
    if let Some(env) = m.env_json() {
        entry[if f == Format::OpenCode { "environment" } else { "env" }] = env;
    }
    if f == Format::OpenCode {
        opencode_servers(root).insert(SERVER.into(), entry);
        return;
    }
    if f == Format::AgentPlugins {
        // The schema allows no other keys, and asks for the declaration.
        root.insert("$schema".into(), json!(MCP_SCHEMA));
    }
    let servers = root.entry(json_key(f)).or_insert_with(|| json!({}));
    if !servers.is_object() {
        *servers = json!({});
    }
    servers.as_object_mut().expect("object").insert(SERVER.into(), entry);
}

fn set_codex(doc: &mut toml_edit::DocumentMut, m: &McpCommand) {
    use toml_edit::{Array, Item, Table, value};
    if !doc.contains_table("mcp_servers") {
        let mut t = Table::new();
        t.set_implicit(true);
        doc["mcp_servers"] = Item::Table(t);
    }
    let mut server = Table::new();
    server["command"] = value(m.command.display().to_string());
    server["args"] = value(m.args.iter().map(String::as_str).collect::<Array>());
    if !m.env.is_empty() {
        let mut env = Table::new();
        for (k, v) in &m.env {
            env[k.as_str()] = value(v.as_str());
        }
        server["env"] = Item::Table(env);
    }
    doc["mcp_servers"][SERVER] = Item::Table(server);
}

fn is_registered(config: &Path, f: Format) -> bool {
    if f == Format::Dsh {
        return dsh::is_registered(config);
    }
    let Ok(text) = std::fs::read_to_string(config) else { return false };
    match f {
        Format::CodexToml => text
            .parse::<toml_edit::DocumentMut>()
            .is_ok_and(|d| d.get("mcp_servers").and_then(|t| t.get(SERVER)).is_some()),
        Format::OpenCode => {
            serde_json::from_str::<Value>(&text).is_ok_and(|v| {
                let Some(mcp) = v.get("mcp") else { return false };
                // The current shape and the deprecated one.
                mcp.get("servers").and_then(|s| s.get(SERVER)).is_some() || mcp.get(SERVER).is_some()
            })
        }
        f => {
            serde_json::from_str::<Value>(&text).is_ok_and(|v| v.get(json_key(f)).and_then(|m| m.get(SERVER)).is_some())
        }
    }
}

/// Loads (or starts) a JSON config, applies `f`, writes it back atomically.
/// Refuses files that aren't plain JSON (comments) rather than lose content.
fn edit_json(path: &Path, f: impl FnOnce(&mut Map<String, Value>)) -> Result<()> {
    let mut root = match std::fs::read_to_string(path) {
        Ok(t) if t.trim().is_empty() => Map::new(),
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(Value::Object(m)) => m,
            Ok(_) => return Err(Error::invalid(format!("{} is not a JSON object; add Loom by hand", path.display()))),
            Err(e) => {
                return Err(Error::invalid(format!(
                    "{} isn't plain JSON ({e}); Loom won't rewrite it — add the \"{SERVER}\" server by hand",
                    path.display()
                )));
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(e) => return Err(Error::Io { context: format!("reading {}", path.display()), source: e }),
    };
    f(&mut root);
    let text = serde_json::to_string_pretty(&Value::Object(root)).expect("json") + "\n";
    fsx::write_atomic(path, text.as_bytes()).ctx(|| format!("writing {}", path.display()))
}

fn edit_toml(path: &Path, f: impl FnOnce(&mut toml_edit::DocumentMut)) -> Result<()> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(Error::Io { context: format!("reading {}", path.display()), source: e }),
    };
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| Error::invalid(format!("{} isn't valid TOML ({e}); Loom won't rewrite it", path.display())))?;
    f(&mut doc);
    fsx::write_atomic(path, doc.to_string().as_bytes()).ctx(|| format!("writing {}", path.display()))
}

/// Copies `path` to `<path>.loom-backup` the first time Loom touches it.
fn backup_once(path: &Path) -> Result<Option<PathBuf>> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".loom-backup");
    let backup = path.with_file_name(name);
    if path.is_file() && !backup.exists() {
        std::fs::copy(path, &backup).ctx(|| format!("backing up {}", path.display()))?;
        return Ok(Some(backup));
    }
    Ok(None)
}

// ---------------------------------------------------------------- Claude Code CLI

/// `claude mcp add -s user loom -- <cmd> mcp`: the supported way to change
/// Claude Code's config (its `~/.claude.json` is rewritten while it runs).
fn claude_cli(claude: &Cli, m: &McpCommand) -> Result<()> {
    let _ = run_cli(claude, &["mcp", "remove", SERVER, "-s", "user"]);
    let mut args: Vec<String> = vec!["mcp".into(), "add".into(), "-s".into(), "user".into()];
    for (k, v) in &m.env {
        args.push("-e".into());
        args.push(format!("{k}={v}"));
    }
    args.push(SERVER.into());
    args.push("--".into());
    args.push(m.command.display().to_string());
    args.extend(m.args.iter().cloned());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_cli(claude, &refs)
}

/// Runs a program and fails with its error output when it doesn't work.
fn run_cli(cli: &Cli, args: &[&str]) -> Result<()> {
    let out = match cli {
        Cli::Local(exe) => {
            let is_script =
                exe.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
            let mut cmd = if is_script {
                let mut c = Command::new("cmd");
                c.arg("/C").arg(exe);
                c
            } else {
                Command::new(exe)
            };
            cmd.args(args).output().ctx(|| format!("running {}", exe.display()))?
        }
        Cli::Wsl { distro, program } => {
            let mut cmd = Command::new("wsl.exe");
            cmd.args(["-d", distro, "--exec", program]);
            cmd.args(args);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                // CREATE_NO_WINDOW: no console flashing when called from the desktop app.
                cmd.creation_flags(0x0800_0000);
            }
            cmd.output().ctx(|| format!("running {program} in WSL: {distro}"))?
        }
    };
    if out.status.success() {
        Ok(())
    } else {
        Err(Error::invalid(format!(
            "{} {}: {}",
            cli.describe(),
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd() -> McpCommand {
        McpCommand {
            command: PathBuf::from(r"C:\Program Files\Loom\loom.exe"),
            args: vec!["mcp".into()],
            env: vec![("LOOM_HOME".into(), r"D:\Mods".into())],
        }
    }

    fn installed_ids(env: &AgentEnv) -> Vec<&'static str> {
        list(env).into_iter().filter(|a| a.installed).map(|a| a.id).collect()
    }

    #[test]
    fn detection() {
        let t = tempfile::tempdir().unwrap();
        let env = AgentEnv::sandbox(t.path());
        assert_eq!(installed_ids(&env), Vec::<&str>::new());
        std::fs::create_dir_all(env.path[0].clone()).unwrap();
        std::fs::write(env.path[0].join("codex.cmd"), "").unwrap();
        std::fs::create_dir_all(env.appdata.join("Claude")).unwrap();
        std::fs::create_dir_all(env.home.join(".cursor")).unwrap();
        assert_eq!(installed_ids(&env), ["claude-desktop", "codex", "cursor"]);
    }

    #[test]
    fn json_agents_merge_and_remove() {
        let t = tempfile::tempdir().unwrap();
        let env = AgentEnv::sandbox(t.path());
        // An existing config with another server and other settings.
        let cfg = env.appdata.join("Claude").join("claude_desktop_config.json");
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        std::fs::write(&cfg, r#"{"theme":"dark","mcpServers":{"other":{"command":"x"}}}"#).unwrap();

        let r = setup(&env, "claude-desktop", &cmd()).unwrap();
        assert!(r.backup.is_some(), "original kept");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
        assert_eq!(v["mcpServers"]["loom"]["args"], json!(["mcp"]));
        assert_eq!(v["mcpServers"]["loom"]["env"]["LOOM_HOME"], r"D:\Mods");
        assert!(list(&env).iter().find(|a| a.id == "claude-desktop").unwrap().mcp);

        // Setting up twice is idempotent; the backup is only made once.
        assert!(setup(&env, "claude-desktop", &cmd()).unwrap().backup.is_none());

        remove(&env, "claude-desktop").unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert!(v["mcpServers"].get("loom").is_none());
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
    }

    #[test]
    fn per_agent_shapes_and_skills() {
        let t = tempfile::tempdir().unwrap();
        let env = AgentEnv::sandbox(t.path());
        for id in
            ["claude-code", "codex", "cursor", "vscode", "opencode", "gemini", "agy", "grok", "pi", "mcode", "dsh"]
        {
            setup(&env, id, &cmd()).unwrap();
        }
        let read = |p: PathBuf| std::fs::read_to_string(p).unwrap();
        let vs: Value = serde_json::from_str(&read(env.appdata.join("Code/User/mcp.json"))).unwrap();
        assert_eq!(vs["servers"]["loom"]["type"], "stdio");
        let oc: Value = serde_json::from_str(&read(env.home.join(".config/opencode/opencode.json"))).unwrap();
        assert_eq!(oc["mcp"]["servers"]["loom"]["command"][1], "mcp");
        assert_eq!(oc["mcp"]["servers"]["loom"]["environment"]["LOOM_HOME"], r"D:\Mods");
        let codex = read(env.home.join(".codex/config.toml"));
        assert!(codex.contains("[mcp_servers.loom]"), "{codex}");
        assert!(codex.contains("[mcp_servers.loom.env]"), "{codex}");
        assert!(read(env.home.join(".claude/skills/loom/SKILL.md")).starts_with("---\nname: loom"));
        assert!(env.home.join(".codex/skills/loom/SKILL.md").is_file());
        assert!(env.home.join(".config/opencode/skills/loom/SKILL.md").is_file());
        let all = list(&env);
        assert!(all.iter().filter(|a| a.id != "claude-desktop").all(|a| a.mcp), "{all:#?}");
        remove(&env, "codex").unwrap();
        assert!(!read(env.home.join(".codex/config.toml")).contains("[mcp_servers.loom]"));
        assert!(!env.home.join(".codex/skills/loom").exists());
    }

    #[test]
    fn pi_and_minimax_code_get_their_own_files() {
        let t = tempfile::tempdir().unwrap();
        let env = AgentEnv::sandbox(t.path());
        setup(&env, "pi", &cmd()).unwrap();
        setup(&env, "mcode", &cmd()).unwrap();

        let pi: Value =
            serde_json::from_str(&std::fs::read_to_string(env.home.join(".pi/agent/mcp.json")).unwrap()).unwrap();
        assert_eq!(pi["mcpServers"]["loom"]["command"], r"C:\Program Files\Loom\loom.exe");
        assert_eq!(pi["mcpServers"]["loom"]["args"], json!(["mcp"]));
        assert!(env.home.join(".pi/agent/skills/loom/SKILL.md").is_file());

        // MiniMax Code's schema allows only "$schema" and "mcpServers", and
        // every server says what kind it is.
        let mcode: Value =
            serde_json::from_str(&std::fs::read_to_string(env.home.join(".minimax/mcp.json")).unwrap()).unwrap();
        assert_eq!(mcode["$schema"], MCP_SCHEMA);
        assert_eq!(mcode["mcpServers"]["loom"]["type"], "stdio");
        assert_eq!(mcode["mcpServers"]["loom"]["args"], json!(["mcp"]));
        assert_eq!(mcode["mcpServers"]["loom"]["env"]["LOOM_HOME"], r"D:\Mods");
        assert!(env.home.join(".minimax/skills/loom/SKILL.md").is_file());

        remove(&env, "mcode").unwrap();
        let mcode: Value =
            serde_json::from_str(&std::fs::read_to_string(env.home.join(".minimax/mcp.json")).unwrap()).unwrap();
        assert!(mcode["mcpServers"].get("loom").is_none(), "{mcode}");
        assert!(!env.home.join(".minimax/skills/loom").exists());
    }

    #[test]
    fn agy_and_grok_get_their_own_files() {
        let t = tempfile::tempdir().unwrap();
        let env = AgentEnv::sandbox(t.path());
        // agy keeps other settings in the same file; they must survive.
        let agy_cfg = env.home.join(".gemini/config/mcp_config.json");
        std::fs::create_dir_all(agy_cfg.parent().unwrap()).unwrap();
        std::fs::write(&agy_cfg, r#"{"trustedWorkspaces":["/home/me"]}"#).unwrap();
        // grok keeps its servers in TOML, next to its other settings.
        let grok_cfg = env.home.join(".grok/config.toml");
        std::fs::create_dir_all(grok_cfg.parent().unwrap()).unwrap();
        std::fs::write(&grok_cfg, "model = \"grok-4\"\n\n[mcp_servers.other]\ncommand = \"x\"\n").unwrap();

        setup(&env, "agy", &cmd()).unwrap();
        setup(&env, "grok", &cmd()).unwrap();

        let agy: Value = serde_json::from_str(&std::fs::read_to_string(&agy_cfg).unwrap()).unwrap();
        assert_eq!(agy["trustedWorkspaces"][0], "/home/me");
        assert_eq!(agy["mcpServers"]["loom"]["args"], json!(["mcp"]));
        assert_eq!(agy["mcpServers"]["loom"]["env"]["LOOM_HOME"], r"D:\Mods");
        assert!(env.home.join(".gemini/config/skills/loom/SKILL.md").is_file());

        let grok = std::fs::read_to_string(&grok_cfg).unwrap();
        assert!(grok.contains("model = \"grok-4\""), "{grok}");
        assert!(grok.contains("[mcp_servers.other]"), "{grok}");
        assert!(grok.contains("[mcp_servers.loom]"), "{grok}");
        assert!(grok.contains("[mcp_servers.loom.env]"), "{grok}");
        assert!(env.home.join(".grok/skills/loom/SKILL.md").is_file());

        remove(&env, "grok").unwrap();
        let grok = std::fs::read_to_string(&grok_cfg).unwrap();
        assert!(!grok.contains("[mcp_servers.loom]"), "{grok}");
        assert!(grok.contains("[mcp_servers.other]"), "{grok}");
        assert!(!env.home.join(".grok/skills/loom").exists());
    }

    #[test]
    fn opencode_keeps_the_shape_its_config_already_uses() {
        let t = tempfile::tempdir().unwrap();
        let env = AgentEnv::sandbox(t.path());
        let cfg = env.home.join(".config/opencode/opencode.json");
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        // The deprecated shape: servers listed directly under "mcp".
        std::fs::write(
            &cfg,
            r#"{"mcp":{"other":{"type":"local","command":["x"]},"loom":{"type":"local","command":["old"]}},"model":"a/model"}"#,
        )
        .unwrap();
        setup(&env, "opencode", &cmd()).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(v["model"], "a/model");
        assert_eq!(v["mcp"]["other"]["command"][0], "x", "the other server stays");
        assert_eq!(v["mcp"]["loom"]["command"][1], "mcp");
        assert!(v["mcp"].get("servers").is_none(), "the shapes aren't mixed: {v}");
        assert!(list(&env).iter().find(|a| a.id == "opencode").unwrap().mcp);
        remove(&env, "opencode").unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert!(v["mcp"].get("loom").is_none(), "{v}");
        assert_eq!(v["mcp"]["other"]["command"][0], "x");
    }

    #[test]
    fn opencode_gets_the_current_shape_in_a_new_config() {
        let t = tempfile::tempdir().unwrap();
        let env = AgentEnv::sandbox(t.path());
        setup(&env, "opencode", &cmd()).unwrap();
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(env.home.join(".config/opencode/opencode.json")).unwrap())
                .unwrap();
        assert_eq!(v["mcp"]["servers"]["loom"]["command"][1], "mcp");
        // A config that already uses the current shape keeps it.
        let cfg = env.home.join(".config/opencode/opencode.json");
        std::fs::write(
            &cfg,
            r#"{"mcp":{"servers":{"ai-memory":{"type":"remote","url":"http://x"}},"timeout":{"startup":1}}}"#,
        )
        .unwrap();
        setup(&env, "opencode", &cmd()).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(v["mcp"]["servers"]["loom"]["command"][1], "mcp");
        assert_eq!(v["mcp"]["servers"]["ai-memory"]["url"], "http://x");
        assert_eq!(v["mcp"]["timeout"]["startup"], 1);
    }

    #[test]
    fn agy_is_told_apart_from_gemini() {
        let t = tempfile::tempdir().unwrap();
        let env = AgentEnv::sandbox(t.path());
        // Antigravity lives in Gemini's folder; neither is the other.
        std::fs::create_dir_all(env.home.join(".gemini/antigravity-cli")).unwrap();
        let ids = installed_ids(&env);
        assert!(ids.contains(&"agy"), "{ids:?}");
        assert!(!ids.contains(&"gemini"), "{ids:?}");
        // Gemini CLI's own settings file is what gives it away.
        std::fs::write(env.home.join(".gemini/settings.json"), "{}").unwrap();
        assert!(installed_ids(&env).contains(&"gemini"));
    }

    #[test]
    fn codex_keeps_existing_settings() {
        let t = tempfile::tempdir().unwrap();
        let env = AgentEnv::sandbox(t.path());
        let cfg = env.home.join(".codex/config.toml");
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        std::fs::write(&cfg, "model = \"gpt-5\"  # my model\n\n[mcp_servers.other]\ncommand = \"x\"\n").unwrap();
        setup(&env, "codex", &cmd()).unwrap();
        let text = std::fs::read_to_string(&cfg).unwrap();
        assert!(text.contains("model = \"gpt-5\"  # my model"), "{text}");
        assert!(text.contains("[mcp_servers.other]"), "{text}");
        assert!(text.contains("[mcp_servers.loom]"), "{text}");
    }

    #[test]
    fn json_with_comments_is_not_rewritten() {
        let t = tempfile::tempdir().unwrap();
        let env = AgentEnv::sandbox(t.path());
        let cfg = env.appdata.join("Code/User/mcp.json");
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        let original = "{\n  // my servers\n  \"servers\": {}\n}\n";
        std::fs::write(&cfg, original).unwrap();
        let err = setup(&env, "vscode", &cmd()).unwrap_err();
        assert!(err.to_string().contains("by hand"), "{err}");
        assert_eq!(std::fs::read_to_string(&cfg).unwrap(), original);
    }

    #[test]
    fn skill_is_valid_agent_skill() {
        let (front, body) = SKILL.trim_start_matches("---\n").split_once("\n---\n").unwrap();
        assert!(front.contains("name: loom") && front.contains("description: "));
        assert!(body.contains("loom_doctor"));
    }

    #[test]
    fn skill_references_are_all_shipped() {
        for (rel, text) in SKILL_FILES.iter().filter(|(r, _)| r.starts_with("references/")) {
            assert!(SKILL.contains(rel), "SKILL.md never points to {rel}");
            assert!(!text.trim().is_empty(), "{rel} is empty");
        }
        let t = tempfile::tempdir().unwrap();
        let p = export_skill(t.path(), false).unwrap();
        assert!(p.is_file() && p.parent().unwrap().join("references/mods.md").is_file());
    }

    #[test]
    fn the_wsl_skill_says_so() {
        let t = tempfile::tempdir().unwrap();
        // The Windows skill knows nothing about WSL.
        let win = export_skill(&t.path().join("win"), false).unwrap();
        let text = std::fs::read_to_string(&win).unwrap();
        assert!(!text.contains("WSL"), "{text}");
        assert!(!text.contains("{{WSL}}"), "the mark is replaced: {text}");
        assert!(!win.parent().unwrap().join("references/wsl.md").exists());

        // The WSL one explains the paths and the Windows side.
        let wsl = export_skill(&t.path().join("wsl"), true).unwrap();
        let text = std::fs::read_to_string(&wsl).unwrap();
        assert!(text.contains("inside WSL"), "{text}");
        assert!(text.contains("wslpath"), "{text}");
        assert!(wsl.parent().unwrap().join("references/wsl.md").is_file());
        assert!(text.contains("references/wsl.md"), "the skill points to it");
    }

    // ------------------------------------------------------------ WSL

    fn wsl_env(root: &Path) -> AgentEnv {
        AgentEnv::wsl_distro("Ubuntu", root.join("home"), false)
    }

    #[test]
    fn windows_paths_become_wsl_paths() {
        assert_eq!(
            mnt_path(r"C:\Users\me\AppData\Local\Programs\Loom\loom.exe"),
            "/mnt/c/Users/me/AppData/Local/Programs/Loom/loom.exe"
        );
        assert_eq!(mnt_path(r"d:\Tools\loom.exe"), "/mnt/d/Tools/loom.exe");
        assert_eq!(mnt_path("/already/linux"), "/already/linux");
    }

    #[test]
    fn wsl_output_is_decoded_whatever_its_encoding() {
        let utf16: Vec<u8> =
            [0xFF, 0xFE].into_iter().chain("Ubuntu\r\nArch\r\n".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(decode_wsl(&utf16).lines().map(str::trim).collect::<Vec<_>>(), ["Ubuntu", "Arch"]);
        assert_eq!(decode_wsl(b"/home/lain\n"), "/home/lain\n");
    }

    #[test]
    fn a_wsl_home_is_a_linux_path_too() {
        let env = AgentEnv::wsl_distro("archlinux", PathBuf::from(r"\\wsl.localhost\archlinux\home\me"), true);
        assert_eq!(env.linux_home().as_deref(), Some("/home/me"));
        let old = AgentEnv::wsl_distro("archlinux", PathBuf::from(r"\\wsl$\archlinux\home\me"), true);
        assert_eq!(old.linux_home().as_deref(), Some("/home/me"));
        assert_eq!(AgentEnv::system().linux_home(), None);
    }

    #[test]
    fn places_are_found_by_name() {
        let t = tempfile::tempdir().unwrap();
        let wsl = wsl_env(t.path());
        assert!(wsl.is_called("wsl") && wsl.is_called("ubuntu") && wsl.is_called("WSL: Ubuntu"));
        assert!(!wsl.is_called("windows") && !wsl.is_called("arch"));
        let here = AgentEnv::system();
        assert!(!here.is_called("ubuntu"), "a distribution is not this machine");
        assert!(here.is_called(&here.label));
        if !crate::wsl::inside() {
            assert!(!here.is_called("wsl"));
        }
    }

    #[test]
    fn in_wsl_loom_is_started_through_interop_with_its_home_as_an_argument() {
        let t = tempfile::tempdir().unwrap();
        let env = wsl_env(t.path());
        std::fs::create_dir_all(env.home.join(".claude")).unwrap();
        let before = list(&env);
        assert!(before.iter().find(|a| a.id == "claude-code").unwrap().installed);
        assert!(before.iter().all(|a| a.location == "WSL: Ubuntu"));
        assert!(before.iter().all(|a| a.id != "claude-desktop" && a.id != "vscode"), "desktop apps have no WSL config");
        assert!(!before.iter().find(|a| a.id == "codex").unwrap().installed);

        let r = setup(&env, "claude-code", &cmd()).unwrap();
        assert_eq!(r.location, "WSL: Ubuntu");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(env.home.join(".claude.json")).unwrap()).unwrap();
        let loom = &v["mcpServers"]["loom"];
        assert_eq!(loom["command"], "/mnt/c/Program Files/Loom/loom.exe");
        assert_eq!(loom["args"], json!(["--home", r"D:\Mods", "mcp"]));
        assert!(loom.get("env").is_none(), "environment variables don't cross into a Windows program");
        assert!(env.home.join(".claude/skills/loom/SKILL.md").is_file());
        let after = list(&env);
        let status = after.iter().find(|a| a.id == "claude-code").unwrap();
        assert!(status.mcp && status.skill == Some(true));

        remove(&env, "claude-code").unwrap();
        assert!(!env.home.join(".claude/skills/loom").exists());
        assert!(!list(&env).iter().find(|a| a.id == "claude-code").unwrap().mcp);
    }

    #[test]
    fn grok_in_wsl_starts_loom_through_interop() {
        let t = tempfile::tempdir().unwrap();
        let env = wsl_env(t.path());
        setup(&env, "grok", &cmd()).unwrap();
        let grok = std::fs::read_to_string(env.home.join(".grok/config.toml")).unwrap();
        assert!(grok.contains("/mnt/c/Program Files/Loom/loom.exe"), "{grok}");
        assert!(grok.contains("--home"), "the library folder can't cross into a Windows program: {grok}");
        assert!(env.home.join(".grok/skills/loom/SKILL.md").is_file());
    }

    #[test]
    fn the_default_library_needs_no_home_argument_in_wsl() {
        let t = tempfile::tempdir().unwrap();
        let env = wsl_env(t.path());
        let plain =
            McpCommand { command: PathBuf::from(r"C:\Loom\loom.exe"), args: vec!["mcp".into()], env: Vec::new() };
        let a = env.adapt(&plain);
        assert_eq!((a.command, a.args), (PathBuf::from("/mnt/c/Loom/loom.exe"), vec!["mcp".to_owned()]));
        // Windows is left as it is.
        assert_eq!(AgentEnv::sandbox(t.path()).adapt(&plain), plain);
    }

    #[test]
    fn deepseek_harness_gets_its_own_files() {
        let t = tempfile::tempdir().unwrap();
        let env = AgentEnv::sandbox(t.path());
        let r = setup(&env, "dsh", &cmd()).unwrap();
        assert_eq!(r.config_path, env.home.join(".dsh/cordis.patch.yml"));
        let patch = std::fs::read_to_string(&r.config_path).unwrap();
        assert!(patch.contains("name: '@deepseek-ai/dsh-mcp-client'"), "{patch}");
        assert!(patch.contains("serverName: 'loom'"), "{patch}");
        assert!(patch.contains(r"command: 'C:\Program Files\Loom\loom.exe'"), "{patch}");
        assert!(env.home.join(".dsh/skills/loom/SKILL.md").is_file());
        let status = list(&env).into_iter().find(|a| a.id == "dsh").unwrap();
        assert!(status.mcp && status.skill == Some(true));

        remove(&env, "dsh").unwrap();
        let patch = std::fs::read_to_string(&r.config_path).unwrap();
        assert!(!patch.contains("dsh-mcp-client"), "{patch}");
        assert!(!env.home.join(".dsh/skills/loom").exists());
    }

    #[test]
    fn files_inside_wsl_are_recognized() {
        assert!(fsx::is_wsl_path(Path::new(r"\\wsl.localhost\Ubuntu\home\me\.claude.json")));
        assert!(fsx::is_wsl_path(Path::new(r"\\WSL$\Ubuntu\home\me")));
        assert!(!fsx::is_wsl_path(Path::new(r"C:\Users\me\.claude.json")));
    }
}
