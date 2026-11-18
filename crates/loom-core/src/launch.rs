//! Starting the game (and tools) inside the profile's virtual view.
//!
//! Two backends, both from openvfs:
//!
//! * **mount** (default when WinFsp, or FUSE on Linux, is available): the
//!   merged view — `[runtime files, enabled mods…, game]`, with a writable
//!   upper layer — is mounted as a real folder and the program runs from
//!   there. Every process sees it, so launchers that start the game as a
//!   child (script extenders) work. A `steam_appid.txt` is added *to the view
//!   only*, so Steam games don't restart themselves from their real folder.
//!   On Linux the view is a FUSE mount that ignores case like Windows does,
//!   and Windows programs run under the game's Proton, in its prefix.
//! * **hook** (Windows only): no driver needed. `openvfs-inject` starts the
//!   program with the openvfs hook DLL, which virtualizes the game folder for
//!   that one process.
//!
//! In both, the game folder itself is never written: writes land in the
//! profile's overwrite folder (or, for tools, in a generated mod).

use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(any(windows, target_os = "linux"))]
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde::Serialize;

use crate::error::{Context, Error, Result};
use crate::library::Game;
use crate::paths::join_rel;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    Mount,
    Hook,
}

impl std::str::FromStr for Mode {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "mount" => Ok(Self::Mount),
            "hook" => Ok(Self::Hook),
            _ => Err(Error::invalid(format!("unknown launch mode {s:?} (mount or hook)"))),
        }
    }
}

/// What to run.
#[derive(Debug, Clone, Default)]
pub struct LaunchOptions {
    /// Executable id from the plugin, or a path relative to the game root.
    /// Default: the plugin's default executable.
    pub exe: Option<String>,
    pub args: Vec<String>,
    pub mode: Option<Mode>,
    /// Stop the game after this long and report. A start that is only a test
    /// (do the plugins load?) doesn't have to wait for a person to quit.
    pub timeout: Option<Duration>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LaunchReport {
    pub mode: Mode,
    pub program: PathBuf,
    /// Where the program saw the game (the mount point, or the game folder).
    pub game_view: PathBuf,
    pub exit_code: Option<i32>,
    /// It was still running at the timeout and was stopped.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub timed_out: bool,
    /// Files written while it ran (now in the overwrite folder / generated mod).
    pub captured: usize,
    pub load_order_files: Vec<PathBuf>,
    /// The game's and its plugins' logs written during the run, with the
    /// lines that look like problems.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub logs: Vec<LogDigest>,
}

/// A log file written during a run.
#[derive(Debug, Clone, Serialize)]
pub struct LogDigest {
    pub path: PathBuf,
    pub bytes: u64,
    /// Lines mentioning errors, disabled or incompatible plugins, missing files…
    pub findings: Vec<String>,
    /// The last lines.
    pub tail: Vec<String>,
}

/// What a supervised run came to.
struct Ran {
    exit_code: Option<i32>,
    timed_out: bool,
    program: PathBuf,
    view: PathBuf,
}

/// Where a run's writes go.
pub(crate) struct Target {
    /// Upper (writable) layer.
    pub upper: PathBuf,
    /// Enabled mods excluded from the lower layers (a generated mod that is
    /// the upper).
    pub exclude: Option<String>,
}

impl Game {
    /// `mount` when WinFsp is available (or configured), else `hook`.
    pub fn launch_mode(&self, requested: Option<Mode>) -> Mode {
        if let Some(m) = requested {
            return m;
        }
        match self.loom.config.launch_mode.as_deref() {
            Some("mount") => Mode::Mount,
            Some("hook") => Mode::Hook,
            _ if mount_available() => Mode::Mount,
            _ => Mode::Hook,
        }
    }

    /// Writes the load order, then runs the game in the virtual view and
    /// waits for it to exit.
    pub fn launch(&self, opts: &LaunchOptions) -> Result<LaunchReport> {
        let program = opts.exe.as_deref().and_then(|id| self.programs().iter().find(|p| p.id == id));
        let (exe, mut args) = match program {
            Some(p) => (p.path.display().to_string(), p.args.clone()),
            None => (self.resolve_exe(opts.exe.as_deref())?, self.default_args(opts.exe.as_deref())),
        };
        args.extend(opts.args.iter().cloned());
        let load_order_files = if self.has_load_order() { self.deploy_load_order()? } else { Vec::new() };
        let target = Target { upper: self.overwrite_dir(), exclude: None };
        let mut report = self.run_in_view(&exe, &args, None, &target, self.launch_mode(opts.mode), opts.timeout)?;
        report.load_order_files = load_order_files;
        Ok(report)
    }

    fn default_args(&self, exe: Option<&str>) -> Vec<String> {
        let spec = self.spec();
        let e = match exe {
            Some(id) => spec.executables.iter().find(|e| e.id == id),
            None => spec.executables.iter().find(|e| e.default),
        };
        e.map(|e| e.args.clone()).unwrap_or_default()
    }

    /// Executable path relative to the game root.
    pub fn resolve_exe(&self, exe: Option<&str>) -> Result<String> {
        let spec = self.spec();
        let found = match exe {
            None => spec.executables.iter().find(|e| e.default).map(|e| e.path.clone()),
            Some(x) => spec
                .executables
                .iter()
                .find(|e| e.id == x)
                .map(|e| e.path.clone())
                .or_else(|| Some(x.replace('\\', "/"))),
        };
        let rel = found.ok_or_else(|| Error::invalid("no executable to start"))?;
        if rel.split('/').any(|c| c == "..") || Path::new(&rel).is_absolute() {
            return Err(Error::invalid(format!("{rel:?} must be a path inside the game folder")));
        }
        if self.provider_of(&rel).is_none() {
            return Err(Error::invalid(format!("{rel} is not in the game folder or any enabled mod")));
        }
        Ok(rel)
    }

    /// The real file behind `rel` in the merged view (highest priority first).
    pub fn provider_of(&self, rel: &str) -> Option<PathBuf> {
        let mut candidates = vec![join_rel(&self.overwrite_dir(), rel)];
        if let Ok(p) = self.profile() {
            candidates.extend(p.enabled().map(|m| join_rel(&self.mods_dir().join(m), rel)));
        }
        candidates.push(join_rel(self.root(), rel));
        candidates.into_iter().find(|p| p.is_file())
    }

    /// Runs `exe` (relative to the game root, or absolute for tools) with the
    /// game folder virtualized. `cwd` defaults to the folder of `exe`.
    /// Where this game's run log lives.
    fn dir_for_logs(&self) -> PathBuf {
        self.library_dir().join("logs")
    }

    pub(crate) fn run_in_view(
        &self,
        exe: &str,
        args: &[String],
        cwd: Option<&Path>,
        target: &Target,
        mode: Mode,
        timeout: Option<Duration>,
    ) -> Result<LaunchReport> {
        std::fs::create_dir_all(&target.upper).ctx(|| format!("creating {}", target.upper.display()))?;
        let before = crate::fsx::walk_files(&target.upper).map_or(0, |f| f.len());
        let layers = self.layer_dirs(target.exclude.as_deref())?;
        let started = SystemTime::now();
        let outcome = match mode {
            Mode::Mount => self.run_mounted(exe, args, cwd, &layers, &target.upper, timeout),
            Mode::Hook => self.run_hooked(exe, args, cwd, &layers, &target.upper, timeout),
        };
        let took = started.elapsed().map_or(0, |d| d.as_millis());
        let ran = match outcome {
            Ok(ran) => ran,
            Err(e) => {
                crate::runlog::append(
                    &self.dir_for_logs(),
                    "runs",
                    &format!("{mode:?} {exe} failed after {took} ms: {e}"),
                );
                return Err(e);
            }
        };
        crate::runlog::append(
            &self.dir_for_logs(),
            "runs",
            &format!(
                "{mode:?} {exe} exit {} after {took} ms{}",
                crate::runlog::code(ran.exit_code),
                if ran.timed_out { " (stopped at the timeout)" } else { "" }
            ),
        );
        let after = crate::fsx::walk_files(&target.upper).map_or(0, |f| f.len());
        Ok(LaunchReport {
            mode,
            program: ran.program,
            game_view: ran.view,
            exit_code: ran.exit_code,
            timed_out: ran.timed_out,
            captured: after.saturating_sub(before),
            load_order_files: Vec::new(),
            logs: self.read_logs(started),
        })
    }

    /// The logs the plugin lists that were written since `since`.
    fn read_logs(&self, since: SystemTime) -> Vec<LogDigest> {
        // Logs are stamped a moment before the clock we read when the run began.
        let since = since.checked_sub(Duration::from_secs(2)).unwrap_or(since);
        let mut found: Vec<(SystemTime, PathBuf)> = self
            .spec()
            .logs
            .iter()
            .filter_map(|t| self.expand_glob_path(t).ok())
            .flatten()
            .filter_map(|p| {
                let modified = std::fs::metadata(&p).ok().filter(std::fs::Metadata::is_file)?.modified().ok()?;
                (modified >= since).then_some((modified, p))
            })
            .collect();
        found.sort_by_key(|(m, _)| std::cmp::Reverse(*m));
        found.dedup_by(|a, b| a.1 == b.1);
        found.into_iter().take(8).filter_map(|(_, p)| digest_log(&p)).collect()
    }

    /// Enabled mod folders, highest priority first.
    fn layer_dirs(&self, exclude: Option<&str>) -> Result<Vec<(String, PathBuf)>> {
        let mut out = Vec::new();
        for m in self.profile()?.enabled() {
            if Some(m) == exclude {
                continue;
            }
            let dir = self.mods_dir().join(m);
            if dir.is_dir() {
                out.push((m.to_owned(), dir));
            }
        }
        Ok(out)
    }

    /// Where the mods are projected while the game runs (mount mode).
    pub(crate) fn mountpoint(&self) -> PathBuf {
        self.library_dir().join("view")
    }

    /// The merged view: runtime files (`steam_appid.txt`), the enabled mods
    /// in priority order, then the game, under the writable `upper`. On
    /// Linux every layer ignores case, as NTFS does for the same layers on
    /// Windows: mods spell `Data/Textures` and `data/textures` freely.
    #[cfg(any(windows, target_os = "linux"))]
    fn view_fs(&self, exe: &str, layers: &[(String, PathBuf)], upper: &Path) -> Result<openvfs::OverlayFs> {
        use openvfs::{FileSystem, MemoryFs, OverlayFs, PhysicalFs, Vfs};
        fn fold<F: FileSystem + 'static>(fs: F) -> Arc<dyn FileSystem> {
            #[cfg(target_os = "linux")]
            {
                Arc::new(openvfs::CaseFoldFs::new(fs))
            }
            #[cfg(not(target_os = "linux"))]
            {
                Arc::new(fs)
            }
        }
        let vfs_err = |e: openvfs::VfsError| Error::Vfs(e.to_string());
        let runtime = Arc::new(MemoryFs::new());
        // Steam games started outside Steam look for steam_appid.txt next
        // to the executable; without it they restart through Steam, from
        // the real folder, without mods. It exists only in the view.
        if let Some(app_id) = self.spec().detect.steam.first()
            && !Path::new(exe).is_absolute()
        {
            let dir = exe.rsplit_once('/').map_or("", |(d, _)| d);
            if !join_rel(self.root(), dir).join("steam_appid.txt").exists() {
                let vfs = Vfs::new(Arc::clone(&runtime));
                if !dir.is_empty() {
                    vfs.create_dir_all(format!("/{dir}")).map_err(vfs_err)?;
                }
                vfs.write(
                    format!("/{}steam_appid.txt", if dir.is_empty() { String::new() } else { format!("{dir}/") }),
                    app_id.to_string(),
                )
                .map_err(vfs_err)?;
            }
        }
        let mut lowers: Vec<Arc<dyn FileSystem>> = vec![fold(runtime)];
        for (_, dir) in layers {
            lowers.push(fold(PhysicalFs::read_only(dir).map_err(vfs_err)?));
        }
        lowers.push(fold(PhysicalFs::read_only(self.root()).map_err(vfs_err)?));
        // Windows ignores case (and so do Windows programs under Wine): a
        // file moved out of a lower layer must stay hidden whatever spelling
        // asks for it (xEdit saves over game files so).
        Ok(OverlayFs::with_layers(fold(PhysicalFs::new(upper).map_err(vfs_err)?), lowers).case_insensitive(true))
    }

    #[cfg(windows)]
    fn run_mounted(
        &self,
        exe: &str,
        args: &[String],
        cwd: Option<&Path>,
        layers: &[(String, PathBuf)],
        upper: &Path,
        timeout: Option<Duration>,
    ) -> Result<Ran> {
        let overlay = self.view_fs(exe, layers, upper)?;
        let point = self.mountpoint();
        if point.exists() && std::fs::read_dir(&point).is_ok_and(|mut d| d.next().is_some()) {
            return Err(Error::Vfs(self.view_busy(&point)));
        }
        let mount =
            openvfs_winfsp::Mount::mount(overlay, &point, openvfs_winfsp::MountOptions::default().volume_label("Loom"))
                .map_err(|e| Error::Vfs(e.to_string()))?;
        let view = PathBuf::from(mount.mountpoint());
        let program = if Path::new(exe).is_absolute() { PathBuf::from(exe) } else { join_rel(&view, exe) };
        let lock = self.view_lock();
        let _ = std::fs::write(&lock, format!("{}\n{}\n", std::process::id(), program.display()));
        let args: Vec<String> = args.iter().map(|a| a.replace("{game}", &view.display().to_string())).collect();
        let dir =
            cwd.map(Path::to_path_buf).or_else(|| program.parent().map(Path::to_path_buf)).unwrap_or(view.clone());
        let child = Command::new(&program)
            .args(&args)
            .current_dir(&dir)
            .stdout(child_stdout())
            .spawn()
            .ctx(|| format!("starting {}", program.display()));
        // The view must outlive every process started from it: a launcher
        // (a script extender's loader) exits at once and leaves the game
        // running, and unmounting under that game kills it.
        let outcome = child.and_then(|c| supervise(c, &view, timeout));
        drop(mount);
        let _ = std::fs::remove_file(&lock);
        let outcome = outcome?;
        Ok(Ran { exit_code: outcome.exit_code, timed_out: outcome.timed_out, program, view })
    }

    /// Written while a program runs in the mounted view: Loom's process id and
    /// the program, so a second start can say who holds the view.
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    fn view_lock(&self) -> PathBuf {
        self.library_dir().join("view.lock")
    }

    /// Why the view can't be mounted: who holds it, when Loom knows.
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    fn view_busy(&self, point: &Path) -> String {
        let held = std::fs::read_to_string(self.view_lock()).ok().and_then(|t| {
            let mut lines = t.lines();
            let pid = lines.next()?.trim().to_owned();
            let program = lines.next()?.trim().to_owned();
            Some((pid, program))
        });
        match held {
            Some((pid, program)) => {
                let name =
                    Path::new(&program).file_name().map_or(program.clone(), |n| n.to_string_lossy().into_owned());
                format!(
                    "the view is in use by {name}, started from Loom (Loom process {pid}). Close it (or wait for it) \
                     before starting something else; if nothing runs, delete {}",
                    point.display()
                )
            }
            None => {
                format!("{} is not empty — is the game already running? If not, delete that folder", point.display())
            }
        }
    }

    /// Linux: the view is a FUSE mount; Windows programs run under the
    /// game's Proton, in its prefix, the way Steam starts them.
    #[cfg(target_os = "linux")]
    fn run_mounted(
        &self,
        exe: &str,
        args: &[String],
        cwd: Option<&Path>,
        layers: &[(String, PathBuf)],
        upper: &Path,
        timeout: Option<Duration>,
    ) -> Result<Ran> {
        let point = self.mountpoint();
        self.clear_stale_view(&point)?;
        if point.exists() && std::fs::read_dir(&point).is_ok_and(|mut d| d.next().is_some()) {
            return Err(Error::Vfs(self.view_busy(&point)));
        }
        // Check what the run needs before mounting anything.
        let compat =
            if crate::proton::is_windows_program(Path::new(exe)) { Some(self.proton_ready(exe)?) } else { None };
        std::fs::create_dir_all(&point).ctx(|| format!("creating {}", point.display()))?;
        let overlay = self.view_fs(exe, layers, upper)?;
        let mount = openvfs_fuse::Mount::mount(
            overlay,
            &point,
            openvfs_fuse::MountOptions::default().case_insensitive(true).fs_name("loom"),
        )
        .map_err(|e| Error::Vfs(format!("mounting the view at {}: {e}", point.display())))?;
        let view = mount.mountpoint().to_path_buf();
        let program = if Path::new(exe).is_absolute() { PathBuf::from(exe) } else { join_rel(&view, exe) };
        let lock = self.view_lock();
        let _ = std::fs::write(&lock, format!("{}\n{}\n", std::process::id(), program.display()));
        let shown = |p: &Path| compat.as_ref().map_or_else(|| p.display().to_string(), |c| c.guest_path(p));
        let args: Vec<String> = args.iter().map(|a| a.replace("{game}", &shown(&view))).collect();
        let dir =
            cwd.map(Path::to_path_buf).or_else(|| program.parent().map(Path::to_path_buf)).unwrap_or(view.clone());
        let mut cmd = if let Some(c) = &compat {
            c.command(&program, &args, &view, &[&view, self.loom.home(), self.root()])?
        } else {
            let mut c = Command::new(&program);
            c.args(&args);
            c
        };
        let child =
            cmd.current_dir(&dir).stdout(child_stdout()).spawn().ctx(|| format!("starting {}", program.display()));
        let outcome = child.and_then(|c| wait_tree(c, timeout, compat.as_ref()));
        // `proton waitforexitandrun` returns once every Windows process in
        // the prefix is gone; nothing runs from the view any more.
        drop(mount);
        let _ = std::fs::remove_file(&lock);
        let (exit_code, timed_out) = outcome?;
        Ok(Ran { exit_code, timed_out, program, view })
    }

    /// Linux: the game's Proton setup, or why a Windows program can't run.
    #[cfg(target_os = "linux")]
    fn proton_ready(&self, exe: &str) -> Result<crate::proton::Compat> {
        let compat = self.compat().ok_or_else(|| {
            Error::invalid(format!(
                "{exe} is a Windows program, and Loom found no Proton prefix for {}: Loom runs games installed \
                 through Steam on Linux (or set `prefix` and `proton` in its instance.toml)",
                self.id()
            ))
        })?;
        if compat.proton.is_none() {
            return Err(Error::invalid(format!(
                "no Proton is installed for Steam app {}: pick one in Steam (game Properties → Compatibility)",
                compat.app_id
            )));
        }
        if !compat.prefix_ready() {
            return Err(Error::invalid(format!(
                "the game's Proton prefix ({}) doesn't exist yet: start the game once from Steam, quit, and try again",
                compat.prefix().display()
            )));
        }
        if !crate::proton::steam_running() {
            return Err(Error::invalid("Steam is not running: open Steam (it can stay minimized) and try again"));
        }
        Ok(compat)
    }

    /// A view still mounted by a Loom that is gone (crashed or killed)
    /// answers nothing; unmount it so the next run can mount again.
    #[cfg(target_os = "linux")]
    fn clear_stale_view(&self, point: &Path) -> Result<()> {
        if !is_mountpoint(point) {
            return Ok(());
        }
        let holder = std::fs::read_to_string(self.view_lock())
            .ok()
            .and_then(|t| t.lines().next().map(|l| l.trim().to_owned()))
            .filter(|pid| !pid.is_empty() && Path::new("/proc").join(pid).exists());
        if holder.is_some() {
            return Err(Error::Vfs(self.view_busy(point)));
        }
        for tool in ["fusermount3", "fusermount"] {
            if Command::new(tool).args(["-u", "-z"]).arg(point).status().is_ok_and(|s| s.success()) {
                let _ = std::fs::remove_file(self.view_lock());
                return Ok(());
            }
        }
        Err(Error::Vfs(format!(
            "{} is still mounted from an earlier run and could not be unmounted; run `fusermount3 -u -z {}`",
            point.display(),
            point.display()
        )))
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    fn run_mounted(
        &self,
        _exe: &str,
        _args: &[String],
        _cwd: Option<&Path>,
        _layers: &[(String, PathBuf)],
        _upper: &Path,
        _timeout: Option<Duration>,
    ) -> Result<Ran> {
        let _ = self;
        Err(Error::Vfs("mount mode needs Windows with WinFsp or Linux with FUSE".into()))
    }

    fn run_hooked(
        &self,
        exe: &str,
        args: &[String],
        cwd: Option<&Path>,
        layers: &[(String, PathBuf)],
        upper: &Path,
        timeout: Option<Duration>,
    ) -> Result<Ran> {
        if crate::library::native_linux() {
            return Err(Error::Vfs("hook mode is Windows-only; on Linux games run in the mounted view (FUSE)".into()));
        }
        let (inject, dll) = openvfs_binaries(self.loom.config.openvfs_dir.as_deref())?;
        let config = serde_json::json!({
            "virtual_root": self.root(),
            "overwrite": upper,
            "layers": layers.iter().map(|(name, dir)| serde_json::json!({ "name": name, "dir": dir, "enabled": true })).collect::<Vec<_>>(),
        });
        let config_path = self.library_dir().join("hook.json");
        crate::fsx::write_atomic(&config_path, serde_json::to_string_pretty(&config).expect("json").as_bytes())
            .ctx(|| format!("writing {}", config_path.display()))?;
        // The injector starts a real file: a program provided by a mod is
        // started from the mod's folder, with the game folder as cwd.
        let program = if Path::new(exe).is_absolute() {
            PathBuf::from(exe)
        } else {
            self.provider_of(exe).ok_or_else(|| Error::invalid(format!("{exe} not found")))?
        };
        let view = self.root().to_path_buf();
        let args: Vec<String> = args.iter().map(|a| a.replace("{game}", &view.display().to_string())).collect();
        let dir = cwd.map_or_else(
            || {
                if Path::new(exe).is_absolute() {
                    program.parent().map(Path::to_path_buf).unwrap_or(view.clone())
                } else {
                    view.clone()
                }
            },
            Path::to_path_buf,
        );
        let child = Command::new(&inject)
            .arg("--dll")
            .arg(&dll)
            .arg("--")
            .arg(&program)
            .args(&args)
            .current_dir(&dir)
            .env("OPENVFS_HOOK_CONFIG", &config_path)
            .stdout(child_stdout())
            .spawn()
            .ctx(|| format!("starting {}", inject.display()))?;
        let (exit_code, timed_out) = wait_or_kill(child, timeout)?;
        Ok(Ran { exit_code, timed_out, program, view })
    }
}

/// Waits for `child`, killing it when `timeout` passes first.
fn wait_or_kill(mut child: std::process::Child, timeout: Option<Duration>) -> Result<(Option<i32>, bool)> {
    let started = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().ctx(|| "waiting for the program".to_owned())? {
            return Ok((status.code(), false));
        }
        if timeout.is_some_and(|t| started.elapsed() >= t) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok((None, true));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(windows)]
struct Supervised {
    exit_code: Option<i32>,
    timed_out: bool,
}

/// Ids of the processes running a program from inside `view` (the mount).
#[cfg(windows)]
fn view_processes(sys: &mut sysinfo::System, view: &Path) -> Vec<sysinfo::Pid> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, UpdateKind};
    let norm = |p: &Path| p.display().to_string().replace('/', "\\").to_lowercase();
    let prefix = format!("{}\\", norm(view).trim_end_matches('\\'));
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet),
    );
    sys.processes()
        .iter()
        .filter(|(_, p)| p.exe().is_some_and(|e| norm(e).starts_with(&prefix)))
        .map(|(pid, _)| *pid)
        .collect()
}

/// Waits for the program and everything it started from the view, up to
/// `timeout`; whatever still runs then is stopped.
#[cfg(windows)]
fn supervise(mut child: std::process::Child, view: &Path, timeout: Option<Duration>) -> Result<Supervised> {
    use std::time::Instant;
    let started = Instant::now();
    let deadline = timeout.map(|t| started + t);
    let mut sys = sysinfo::System::new();
    let mut exited: Option<(Option<i32>, Instant)> = None;
    let mut seen_others = false;
    let mut timed_out = false;
    loop {
        if exited.is_none()
            && let Some(status) = child.try_wait().ctx(|| "waiting for the program".to_owned())?
        {
            exited = Some((status.code(), Instant::now()));
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            timed_out = true;
            break;
        }
        if let Some((_, at)) = exited {
            let running = !view_processes(&mut sys, view).is_empty();
            // A launcher exits within seconds and leaves the game it started;
            // give that game time to show up. A program that ran for a while
            // has nothing more to wait for once nothing runs from the view.
            let grace =
                if started.elapsed() < Duration::from_secs(20) { Duration::from_secs(3) } else { Duration::ZERO };
            if running {
                seen_others = true;
            } else if seen_others || at.elapsed() >= grace {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    if timed_out {
        // Stop the program, what runs from the view, and everything those
        // started, then wait until the view is free to unmount.
        for _ in 0..20 {
            let mut doomed: std::collections::HashSet<sysinfo::Pid> =
                view_processes(&mut sys, view).into_iter().collect();
            if exited.is_none() {
                doomed.insert(sysinfo::Pid::from_u32(child.id()));
            }
            loop {
                let more: Vec<_> = sys
                    .processes()
                    .iter()
                    .filter(|(pid, p)| !doomed.contains(*pid) && p.parent().is_some_and(|pp| doomed.contains(&pp)))
                    .map(|(pid, _)| *pid)
                    .collect();
                if more.is_empty() {
                    break;
                }
                doomed.extend(more);
            }
            if doomed.is_empty() {
                break;
            }
            for pid in &doomed {
                if let Some(p) = sys.process(*pid) {
                    p.kill();
                }
            }
            std::thread::sleep(Duration::from_millis(500));
            if exited.is_none() {
                exited =
                    child.try_wait().ctx(|| "waiting for the program".to_owned())?.map(|s| (s.code(), Instant::now()));
            }
        }
        if exited.is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    Ok(Supervised { exit_code: exited.and_then(|(code, _)| code), timed_out })
}

/// Words that make a log line worth showing.
const LOG_KEYWORDS: &[&str] = &[
    "error",
    "fatal",
    "fail",
    "disabled",
    "incompatible",
    "crash",
    "exception",
    "could not",
    "couldn't",
    "unable",
    "missing",
    "not found",
    "invalid",
    "refus",
    "no version",
    "requires",
    "warning",
];

fn shorten_line(line: &str) -> String {
    let line = line.trim();
    if line.chars().count() <= 240 {
        line.to_owned()
    } else {
        let mut cut: String = line.chars().take(240).collect();
        cut.push('…');
        cut
    }
}

/// The lines of a log that look like problems, and its end.
fn digest_log(path: &Path) -> Option<LogDigest> {
    use std::io::{Read, Seek, SeekFrom};
    // Logs can be large; the problems that matter are in the last part.
    const WINDOW: u64 = 512 * 1024;
    let mut file = std::fs::File::open(path).ok()?;
    let bytes = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(bytes.saturating_sub(WINDOW))).ok()?;
    let mut raw = Vec::new();
    file.read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let mut findings: Vec<String> = Vec::new();
    for l in &lines {
        let lower = l.to_lowercase();
        if LOG_KEYWORDS.iter().any(|k| lower.contains(k)) {
            let l = shorten_line(l);
            if findings.last() != Some(&l) {
                findings.push(l);
            }
            if findings.len() >= 40 {
                break;
            }
        }
    }
    let tail = lines.iter().rev().take(12).rev().map(|l| shorten_line(l)).collect();
    Some(LogDigest { path: path.to_path_buf(), bytes, findings, tail })
}

/// A launched program's stdout goes to our stderr: our stdout carries
/// results (JSON for agents) and must stay clean.
fn child_stdout() -> std::process::Stdio {
    std::process::Stdio::from(std::io::stderr())
}

/// `true` when the WinFsp runtime can be loaded.
pub fn mount_available() -> bool {
    #[cfg(windows)]
    {
        openvfs_winfsp::Mount::is_available()
    }
    #[cfg(target_os = "linux")]
    {
        crate::library::native_linux() && openvfs_fuse::Mount::is_available()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        false
    }
}

/// Linux: whether `path` is a mount point (a line of `/proc/self/mountinfo`).
#[cfg(target_os = "linux")]
fn is_mountpoint(path: &Path) -> bool {
    let Ok(info) = std::fs::read_to_string("/proc/self/mountinfo") else { return false };
    let want = path.display().to_string();
    // Field 5 is the mount point, with spaces and other bytes escaped as octal.
    info.lines().filter_map(|l| l.split(' ').nth(4)).any(|m| unescape_mountinfo(m) == want)
}

#[cfg(target_os = "linux")]
fn unescape_mountinfo(field: &str) -> String {
    let mut out = Vec::new();
    let b = field.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 4 <= b.len() && b[i + 1..i + 4].iter().all(u8::is_ascii_digit) {
            out.push(u8::from_str_radix(&field[i + 1..i + 4], 8).unwrap_or(b'?'));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Linux: waits for the program and, at the timeout, stops it with
/// everything it started (and the prefix's Wine processes).
#[cfg(target_os = "linux")]
fn wait_tree(
    child: std::process::Child,
    timeout: Option<Duration>,
    compat: Option<&crate::proton::Compat>,
) -> Result<(Option<i32>, bool)> {
    let pid = sysinfo::Pid::from_u32(child.id());
    let mut child = child;
    let started = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().ctx(|| "waiting for the program".to_owned())? {
            return Ok((status.code(), false));
        }
        if timeout.is_some_and(|t| started.elapsed() >= t) {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let mut sys = sysinfo::System::new();
    for _ in 0..10 {
        sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        let mut doomed: std::collections::HashSet<sysinfo::Pid> = std::iter::once(pid).collect();
        loop {
            let more: Vec<_> = sys
                .processes()
                .iter()
                .filter(|(p, proc_)| !doomed.contains(*p) && proc_.parent().is_some_and(|pp| doomed.contains(&pp)))
                .map(|(p, _)| *p)
                .collect();
            if more.is_empty() {
                break;
            }
            doomed.extend(more);
        }
        for p in &doomed {
            if let Some(proc_) = sys.process(*p) {
                proc_.kill();
            }
        }
        // Wine processes may have been handed to the runtime's reaper;
        // the prefix's wineserver ends them all.
        if let Some(c) = compat
            && let Some(proton) = &c.proton
        {
            let _ = Command::new(proton.join("files").join("bin").join("wineserver"))
                .arg("-k")
                .env("WINEPREFIX", c.prefix())
                .status();
        }
        std::thread::sleep(Duration::from_millis(500));
        if child.try_wait().ctx(|| "waiting for the program".to_owned())?.is_some() {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    Ok((None, true))
}

/// `(openvfs-inject.exe, openvfs_hook.dll)` from the configured folder, the
/// running executable's folder, or `PATH`.
pub fn openvfs_binaries(configured: Option<&Path>) -> Result<(PathBuf, PathBuf)> {
    let mut dirs: Vec<PathBuf> = configured.map(Path::to_path_buf).into_iter().collect();
    if let Ok(exe) = std::env::current_exe()
        && let Some(d) = exe.parent()
    {
        dirs.push(d.to_path_buf());
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    for d in dirs {
        let (inject, dll) = (d.join("openvfs-inject.exe"), d.join("openvfs_hook.dll"));
        if inject.is_file() && dll.is_file() {
            return Ok((inject, dll));
        }
    }
    Err(Error::Vfs(
        "hook mode needs openvfs-inject.exe and openvfs_hook.dll — put them next to loom.exe or set openvfs_dir; \
         or install WinFsp (winget install WinFsp.WinFsp) to use mount mode"
            .into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    #[test]
    fn a_busy_view_names_what_holds_it() {
        let w = crate::testutil::world();
        let point = w.game.mountpoint();
        assert!(w.game.view_busy(&point).contains("is the game already running"));
        std::fs::write(w.game.view_lock(), "4242\nC:\\Loom\\tools\\DynDOLOD\\TexGenx64.exe\n").unwrap();
        let msg = w.game.view_busy(&point);
        assert!(msg.contains("TexGenx64.exe") && msg.contains("4242"), "{msg}");
    }

    #[test]
    fn a_log_is_reduced_to_what_matters() {
        let t = tempfile::tempdir().unwrap();
        let log = t.path().join("skse64.log");
        let mut text = String::from("SKSE64 runtime: 1.6.1179\nchecking plugin a.dll\n");
        text.push_str("plugin b.dll (00000000 b 00000000) disabled, no version data\n");
        text.push_str("plugin b.dll (00000000 b 00000000) disabled, no version data\n");
        text.push_str("plugin c.dll loaded correctly\n");
        text.push_str("FATAL: could not load d.dll\n");
        for i in 0..30 {
            writeln!(text, "noise line {i}").unwrap();
        }
        std::fs::write(&log, text).unwrap();
        let d = digest_log(&log).unwrap();
        assert_eq!(
            d.findings,
            ["plugin b.dll (00000000 b 00000000) disabled, no version data", "FATAL: could not load d.dll"],
            "repeated lines count once"
        );
        assert_eq!(d.tail.len(), 12);
        assert_eq!(d.tail.last().unwrap(), "noise line 29");
        assert!(digest_log(&t.path().join("missing.log")).is_none());
    }

    #[test]
    fn long_logs_and_lines_are_bounded() {
        let t = tempfile::tempdir().unwrap();
        let log = t.path().join("big.log");
        let mut text = String::new();
        for i in 0..500 {
            writeln!(text, "error number {i}: {}", "x".repeat(400)).unwrap();
        }
        std::fs::write(&log, text).unwrap();
        let d = digest_log(&log).unwrap();
        assert_eq!(d.findings.len(), 40);
        assert!(d.findings.iter().all(|l| l.chars().count() <= 241));
    }

    #[cfg(windows)]
    #[test]
    fn a_program_that_outlives_the_timeout_is_stopped() {
        let child = Command::new("cmd").args(["/c", "ping -n 30 127.0.0.1 >nul"]).spawn().unwrap();
        let started = std::time::Instant::now();
        let (code, timed_out) = wait_or_kill(child, Some(Duration::from_millis(600))).unwrap();
        assert!(timed_out && code.is_none());
        assert!(started.elapsed() < Duration::from_secs(10));
        let quick = Command::new("cmd").args(["/c", "exit 3"]).spawn().unwrap();
        assert_eq!(wait_or_kill(quick, Some(Duration::from_secs(30))).unwrap(), (Some(3), false));
    }
}
