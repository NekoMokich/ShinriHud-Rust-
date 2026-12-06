use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

use crate::api::Api;
use crate::game::GameManager;
use crate::store::Store;

pub struct AppCtx {
    pub app: AppHandle,
    pub store: Arc<Store>,
    pub api: Arc<Api>,
    pub game: Arc<GameManager>,
    pub window: Arc<Mutex<Option<WebviewWindow>>>,
    pub tray_ok: Arc<AtomicBool>,
    pub passed_checks: Arc<AtomicBool>,
    pub protocol: Arc<Mutex<Option<String>>>,
    pub box_path: Option<PathBuf>,
}

impl Clone for AppCtx {
    fn clone(&self) -> Self {
        Self {
            app: self.app.clone(),
            store: self.store.clone(),
            api: self.api.clone(),
            game: self.game.clone(),
            window: self.window.clone(),
            tray_ok: self.tray_ok.clone(),
            passed_checks: self.passed_checks.clone(),
            protocol: self.protocol.clone(),
            box_path: self.box_path.clone(),
        }
    }
}

impl AppCtx {
    pub fn emit_args(&self, event: &str, args: Vec<Value>) {
        let _ = self
            .app
            .emit(&format!("st-event-{event}"), args);
    }

    pub fn emit_launch_state(&self, value: Value) {
        self.emit_args("gmodLaunchState", vec![value]);
    }

    pub fn emit_pid(&self, pid: Option<u32>) {
        self.emit_args("gmodUpdatePid", vec![json!(pid)]);
    }

    pub fn emit_host_integrity(&self) {
        self.emit_args("hostIntegrityFailed", vec![json!({ "kind": "resources" })]);
    }

    pub fn emit_api_base(&self, base: Option<String>) {
        self.emit_args("stApiBaseUrlChanged", vec![json!(base)]);
    }

    pub fn window(&self) -> Option<WebviewWindow> {
        self.window.lock().ok().and_then(|window| window.clone())
    }

    pub fn show_window(&self) {
        if let Some(window) = self.window() {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
            self.emit_args("hubWindowVisible", vec![json!(true)]);
            self.game.scan(self, false);
        }
    }

    pub fn hide_window(&self) {
        if let Some(window) = self.window() {
            let _ = window.hide();
            self.emit_args("hubWindowVisible", vec![json!(false)]);
        }
    }

    pub fn minimize_window(&self) {
        if self.tray_ok.load(Ordering::SeqCst) {
            self.hide_window();
        } else if let Some(window) = self.window() {
            let _ = window.minimize();
        }
    }

    pub fn toggle_fullscreen(&self) {
        if let Some(window) = self.window() {
            let fullscreen = !window.is_fullscreen().unwrap_or(false);
            let _ = window.set_fullscreen(fullscreen);
            self.store
                .set("windowFullScreen", Value::Bool(fullscreen));
            self.emit_args("hubFullScreen", vec![json!(fullscreen)]);
        }
    }

    pub fn save_window_bounds(&self) {
        if let Some(window) = self.window() {
            if window.is_fullscreen().unwrap_or(false) || window.is_minimized().unwrap_or(false) {
                return;
            }
            if let Ok(size) = window.inner_size() {
                if size.width > 0 && size.height > 0 {
                    self.store.set(
                        "windowBounds",
                        json!({
                            "width": size.width,
                            "height": size.height,
                        }),
                    );
                }
            }
        }
    }

    pub fn game_running(&self) -> bool {
        self.game.get_pid().is_some()
    }

    pub fn hide_for_game(&self) {
        self.game.set_restore_on_close(true);
        self.hide_window();
    }

    pub fn close_requested(&self) {
        if self.game_running() {
            self.hide_for_game();
        } else {
            self.app.exit(0);
        }
    }

    pub fn quit_app(&self) {
        self.app.exit(0);
    }

    pub fn on_game_closed(&self) {
        let behavior = self
            .store
            .get_string("hubAfterLaunch")
            .filter(|value| matches!(value.as_str(), "nothing" | "hide" | "close"))
            .unwrap_or_else(|| {
                if self.store.get_bool("minimizeOnJoin") == Some(false) {
                    "nothing".to_string()
                } else {
                    "hide".to_string()
                }
            });
        let restore = self.game.take_restore_on_close() || behavior == "hide";
        if restore {
            self.show_window();
        }
    }

    pub fn set_protocol_from_args(&self, args: &[String]) {
        if let Some(url) = args.iter().find(|arg| arg.starts_with("st://")) {
            if let Ok(mut protocol) = self.protocol.lock() {
                *protocol = Some(url.clone());
            }
        }
    }

    pub fn protocol(&self) -> Option<String> {
        self.protocol.lock().ok().and_then(|protocol| protocol.clone())
    }

    pub fn set_passed_checks(&self) {
        self.passed_checks.store(true, Ordering::SeqCst);
    }

    pub fn handle_protocol(&self, url: &str) {
        let rest = url.strip_prefix("st://").unwrap_or("");
        let mut parts = rest.split('/');
        let action = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("");
        if action != "connect" {
            return;
        }
        let valid = is_ip_port(target);
        if !valid {
            return;
        }
        if let Some(gmod) = self.store.get_string("gmodPath") {
            let branch = crate::steam::betakey(std::path::Path::new(&gmod));
            self.game.set_branch(branch);
        }
        let url = format!("steam://connect/{target}");
        if let Err(error) = open::that(&url) {
            crate::log::warn(&format!("[protocol] failed to open {url}: {error}"));
        }
    }

    pub fn rebuild_tray_menu(&self) {
        let code = self
            .store
            .get_string("language")
            .filter(|value| crate::locale::is_supported(value))
            .unwrap_or_else(crate::locale::language_code);
        crate::tray::update_menu(&self.app, &code);
    }
}

fn is_ip_port(value: &str) -> bool {
    let Some((ip, port)) = value.rsplit_once(':') else {
        return false;
    };
    if port.len() != 5 || !port.chars().all(|ch| ch.is_ascii_digit()) {
        return false;
    }
    let parts: Vec<&str> = ip.split('.').collect();
    if parts.len() != 4 {
        return false;
    }
    parts.iter().all(|part| {
        !part.is_empty()
            && part.len() <= 3
            && part.chars().all(|ch| ch.is_ascii_digit())
            && part.parse::<u16>().map(|n| n <= 255).unwrap_or(false)
    })
}

pub fn state_of(app: &AppHandle) -> tauri::State<'_, AppCtx> {
    app.state::<AppCtx>()
}
