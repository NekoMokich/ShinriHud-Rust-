use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::log;
use crate::paths;
use crate::process::{self, ProcInfo};
use crate::state::AppCtx;

const STUB_NAMES: &[&str] = &[
    "shinri-trial.exe",
    "st-gmod.exe",
    "st-gmod-x86.exe",
    "st-gmod-x64.exe",
];
const STEAM_URL: &str = "steam://open/games/details/4000";
const STEAM_TIMEOUT: Duration = Duration::from_secs(120);
const CANCEL_MESSAGE: &str = "LAUNCH_CANCELLED";

struct Inner {
    pid: Option<u32>,
    stub_pids: HashSet<u32>,
    branch: String,
    abort: Option<std::sync::Arc<AtomicBool>>,
    restore_on_close: bool,
}

pub struct ScanResult {
    pub shinri: Vec<u32>,
    pub steam_running: bool,
}

pub struct GameManager {
    inner: Mutex<Inner>,
    stock_running: AtomicBool,
    generation: AtomicU64,
    scan_lock: Mutex<()>,
}

impl GameManager {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                pid: None,
                stub_pids: HashSet::new(),
                branch: String::new(),
                abort: None,
                restore_on_close: false,
            }),
            stock_running: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            scan_lock: Mutex::new(()),
        }
    }

    pub fn get_pid(&self) -> Option<u32> {
        self.inner.lock().ok().and_then(|inner| inner.pid)
    }

    pub fn has_live_child(&self) -> bool {
        match self.get_pid() {
            Some(pid) => is_alive(pid),
            None => false,
        }
    }

    pub fn set_restore_on_close(&self, value: bool) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.restore_on_close = value;
        }
    }

    pub fn take_restore_on_close(&self) -> bool {
        self.inner
            .lock()
            .map(|mut inner| std::mem::replace(&mut inner.restore_on_close, false))
            .unwrap_or(false)
    }

    pub fn set_branch(&self, branch: String) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.branch = branch;
        }
    }

    pub fn cancel_launch(&self) {
        if let Ok(inner) = self.inner.lock() {
            if let Some(token) = inner.abort.as_ref() {
                token.store(true, Ordering::SeqCst);
            }
        }
    }

    pub fn scan(&self, ctx: &AppCtx, verbose: bool) {
        if let Err(error) = self.refresh_process_status(ctx, verbose) {
            log::warn(&format!("[gmod] non-fatal: process scan failed: {error}"));
        }
    }

    fn refresh_process_status(&self, ctx: &AppCtx, verbose: bool) -> Result<ScanResult, String> {
        let generation = self.generation.load(Ordering::SeqCst);
        let gmod = ctx.store.get_string("gmodPath").map(PathBuf::from);

        // The scan lock is dropped before any callback runs, because the
        // callbacks (show window / on game closed) trigger a new scan.
        let (result, changed, closed) = {
            let _guard = self
                .scan_lock
                .lock()
                .map_err(|_| "process scan lock poisoned".to_string())?;

            let processes = process::list_processes();
            let steam_running = process::steam_running(&processes);
            let (shinri, stock) = classify(&processes, gmod.as_deref());

            if verbose {
                self.stock_running.store(!stock.is_empty(), Ordering::SeqCst);
            }

            let mut inner = self
                .inner
                .lock()
                .map_err(|_| "process state lock poisoned".to_string())?;

            let result = ScanResult {
                shinri,
                steam_running,
            };

            if self.generation.load(Ordering::SeqCst) != generation {
                (result, false, false)
            } else {
                let old = inner.pid;
                let resolved = match old {
                    Some(pid) if result.shinri.contains(&pid) || is_alive(pid) => Some(pid),
                    _ => result.shinri.first().copied(),
                };

                if let Some(pid) = resolved {
                    inner.stub_pids.insert(pid);
                }
                inner.pid = resolved;

                (
                    result,
                    old != resolved,
                    old.is_some() && resolved.is_none(),
                )
            }
        };

        if closed {
            ctx.on_game_closed();
        } else if changed {
            ctx.emit_pid(self.get_pid());
        }

        Ok(result)
    }

    fn forget_pid(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut inner) = self.inner.lock() {
            inner.pid = None;
        }
    }

    pub fn start_process(&self, ctx: &AppCtx) -> Result<(), String> {
        let scan = self
            .refresh_process_status(ctx, true)
            .map_err(|error| error.to_string())?;

        if self.get_pid().is_some() {
            return Err("GMOD_ALREADY_RUNNING".to_string());
        }
        if self.stock_running.load(Ordering::SeqCst) {
            return Err("GMOD_STOCK_RUNNING".to_string());
        }
        if self.has_live_child() {
            return Err("GMOD_ALREADY_RUNNING".to_string());
        }

        {
            let inner = self
                .inner
                .lock()
                .map_err(|_| "process state lock poisoned".to_string())?;
            if let Some(token) = inner.abort.as_ref() {
                if !token.load(Ordering::SeqCst) {
                    return Err("Launch already in progress".to_string());
                }
            }
        }

        let token = std::sync::Arc::new(AtomicBool::new(false));
        if let Ok(mut inner) = self.inner.lock() {
            inner.abort = Some(token.clone());
        }

        let result = self.launch(ctx, &scan, &token);

        if let Ok(mut inner) = self.inner.lock() {
            if inner
                .abort
                .as_ref()
                .map(|current| std::sync::Arc::ptr_eq(current, &token))
                .unwrap_or(false)
            {
                inner.abort = None;
            }
        }
        ctx.emit_launch_state(Value::Null);
        result
    }

    fn launch(
        &self,
        ctx: &AppCtx,
        scan: &ScanResult,
        token: &AtomicBool,
    ) -> Result<(), String> {
        let started = Instant::now();
        ctx.emit_launch_state(json!({ "phase": "launching" }));

        wait_for_steam(ctx, scan, token)?;

        ctx.emit_launch_state(json!({ "phase": "launching" }));

        let gmod_path = ctx
            .store
            .get_string("gmodPath")
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "GMod path is not configured".to_string())?;
        let gmod_path = PathBuf::from(gmod_path);

        let branch = crate::steam::betakey(&gmod_path);
        self.set_branch(branch);

        self.forget_pid();
        ctx.emit_pid(None);

        check_cancel(token)?;

        let box_path = ctx
            .box_path
            .clone()
            .ok_or_else(|| "host.shinri.box not found".to_string())?;

        let host = crate::host::ensure_host(&gmod_path, &box_path).map_err(|error| {
            if error.starts_with("RESOURCES_INTEGRITY") {
                ctx.emit_host_integrity();
            }
            error
        })?;

        let game_log = log::create_game_log();
        let args = build_args(ctx);
        let proton = proton_path(ctx);

        log::info(&format!(
            "[gmod] launching via proton {} {}",
            proton.display(),
            host.stub_path.display()
        ));

        let mut command = Command::new(&proton);
        command
            .arg("run")
            .arg(&host.stub_path)
            .args(&args)
            .current_dir(&host.host_dir)
            .env("ST_GMOD_ROOT", paths::to_win_path(&gmod_path))
            .env("ST_CLIENT_DLL", paths::to_win_path(&host.client_dll))
            .env("ST_GAME_LOG", paths::to_win_path(&game_log))
            .env("SteamAppId", "4000")
            .env("SteamGameId", "4000")
            .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", steam_root(ctx))
            .env("STEAM_COMPAT_DATA_PATH", compat_data(ctx, &gmod_path))
            .env("SteamClientLaunch", "1")
            .env("SteamEnv", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }

        let mut child = command.spawn().map_err(|error| {
            log::error(&format!("[gmod] proton spawn failed: {error}"));
            format!("{}", error)
        })?;

        let pid = child.id();
        if pid == 0 {
            return Err("GMod process not detected".to_string());
        }

        if let Ok(mut inner) = self.inner.lock() {
            inner.stub_pids.insert(pid);
            inner.pid = Some(pid);
        }
        ctx.emit_pid(Some(pid));

        let ctx_handle = ctx.clone();
        let manager_pid = pid;
        let manager = ctx.game.clone();
        std::thread::spawn(move || {
            let _ = child.wait();
            if manager.get_pid() == Some(manager_pid) {
                manager.forget_pid();
                ctx_handle.emit_pid(None);
                ctx_handle.on_game_closed();
            }
        });

        log::info(&format!(
            "[gmod] started pid {pid} in {}ms",
            started.elapsed().as_millis()
        ));
        Ok(())
    }
}

fn classify(processes: &[ProcInfo], gmod: Option<&Path>) -> (Vec<u32>, Vec<u32>) {
    let mut shinri = Vec::new();
    let mut stock = Vec::new();
    for process in processes {
        let name = process.name.to_lowercase();
        if STUB_NAMES.iter().any(|stub| *stub == name) {
            shinri.push(process.pid);
        } else if name == "gmod.exe" || name == "gmod_win64.exe" {
            stock.push(process.pid);
        } else if name == "hl2.exe" && is_gmod_hl2(process, gmod) {
            stock.push(process.pid);
        }
    }
    (shinri, stock)
}

fn is_gmod_hl2(process: &ProcInfo, gmod: Option<&Path>) -> bool {
    if let Some(root) = gmod {
        if let Some(cwd) = process.cwd.as_ref() {
            if cwd.starts_with(root) {
                return true;
            }
        }
        let root_text = root.to_string_lossy().to_lowercase();
        if process.cmdline_contains(&root_text) {
            return true;
        }
    }
    process.cmdline_contains("garrysmod")
}

fn is_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

fn check_cancel(token: &AtomicBool) -> Result<(), String> {
    if token.load(Ordering::SeqCst) {
        Err(CANCEL_MESSAGE.to_string())
    } else {
        Ok(())
    }
}

fn sleep_cancel(duration: Duration, token: &AtomicBool) -> Result<(), String> {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        check_cancel(token)?;
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn wait_for_steam(ctx: &AppCtx, scan: &ScanResult, token: &AtomicBool) -> Result<(), String> {
    if scan.steam_running || process::steam_running(&process::list_processes()) {
        return Ok(());
    }

    ctx.emit_launch_state(json!({ "phase": "waitingSteam" }));
    if open::that(STEAM_URL).is_err() {
        return Err("STEAM_PROTOCOL".to_string());
    }

    let start = Instant::now();
    loop {
        check_cancel(token)?;
        let processes = process::list_processes();
        if process::steam_running(&processes) {
            return Ok(());
        }
        if start.elapsed() >= STEAM_TIMEOUT {
            return Err("STEAM_LOGIN_TIMEOUT".to_string());
        }
        sleep_cancel(Duration::from_secs(1), token)?;
    }
}

fn build_args(ctx: &AppCtx) -> Vec<String> {
    let region = ctx
        .store
        .get_string("region")
        .filter(|value| matches!(value.as_str(), "cis" | "eu"))
        .unwrap_or_else(|| "cis".to_string());
    let language = ctx
        .store
        .get_string("language")
        .filter(|value| crate::locale::is_supported(value))
        .unwrap_or_else(crate::locale::language_code);
    let animations = if ctx.store.get_bool("uiAnimations") == Some(false) {
        "0"
    } else {
        "1"
    };
    vec![
        "-steam".to_string(),
        "-noworkshop".to_string(),
        "-game".to_string(),
        "garrysmod".to_string(),
        "-st_region".to_string(),
        region,
        "-st_language".to_string(),
        language,
        "-st_animations".to_string(),
        animations.to_string(),
    ]
}

fn steam_root(ctx: &AppCtx) -> PathBuf {
    if let Some(path) = ctx.store.get_string("steamPath") {
        let candidate = PathBuf::from(path);
        if candidate.join("steamapps").is_dir() {
            return candidate;
        }
    }
    let home = paths::home_dir();
    let candidates = [
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".steam/root"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ];
    candidates
        .into_iter()
        .find(|candidate| candidate.join("steamapps").is_dir())
        .unwrap_or_else(|| home.join(".local/share/Steam"))
}

fn compat_data(ctx: &AppCtx, gmod_path: &Path) -> PathBuf {
    if let Some(steamapps) = gmod_path.parent().and_then(Path::parent) {
        let candidate = steamapps.join("compatdata/4000");
        if candidate.is_dir() {
            return candidate;
        }
    }
    steam_root(ctx).join("steamapps/compatdata/4000")
}

fn proton_path(ctx: &AppCtx) -> PathBuf {
    if let Ok(value) = std::env::var("ST_PROTON") {
        if !value.is_empty() {
            let candidate = PathBuf::from(&value);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    let common = steam_root(ctx).join("steamapps/common");
    for name in [
        "Proton - Experimental",
        "Proton 9.0",
        "Proton 8.0",
        "Proton 7.0",
    ] {
        let candidate = common.join(name).join("proton");
        if candidate.is_file() {
            return candidate;
        }
    }
    if let Ok(entries) = std::fs::read_dir(&common) {
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with("Proton") {
                    Some(name)
                } else {
                    None
                }
            })
            .collect();
        names.sort();
        for name in names.into_iter().rev() {
            let candidate = common.join(name).join("proton");
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from("proton")
}
