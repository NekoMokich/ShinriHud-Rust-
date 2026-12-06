use chrono::Local;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::paths;

static LOG_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

fn now_full() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn date_only() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

fn stamp_minutes() -> String {
    Local::now().format("%Y-%m-%d_%H_%M").to_string()
}

fn stamp_seconds() -> String {
    Local::now().format("%S").to_string()
}

fn current_path() -> PathBuf {
    if let Ok(guard) = LOG_PATH.lock() {
        if let Some(path) = guard.as_ref() {
            return path.clone();
        }
    }
    let path = paths::logs_dir()
        .join("hub")
        .join(format!("{}.log", date_only()));
    if let Ok(mut guard) = LOG_PATH.lock() {
        *guard = Some(path.clone());
    }
    path
}

pub fn init() {
    let _ = fs::create_dir_all(paths::logs_dir().join("hub"));
    let _ = fs::create_dir_all(paths::logs_dir().join("game"));
    let path = current_path();
    append_raw(
        &path,
        &format!(
            "--------\nShinri Hub 26.12.7195 channel=prod rust\nstarted={}\n--------\n\n",
            now_full()
        ),
    );
    info("hub started (rust/tauri)");
}

pub fn header(kind: &str) -> String {
    match kind {
        "hub" => format!(
            "--------\nShinri Hub 26.12.7195 channel=prod rust\nstarted={}\n--------\n\n",
            now_full()
        ),
        _ => format!(
            "--------\nShinri Trial game session channel=prod version=26.12.7195\nstarted={}\n--------\n\n",
            now_full()
        ),
    }
}

pub fn game_log_path() -> PathBuf {
    let dir = paths::logs_dir().join("game");
    let _ = fs::create_dir_all(&dir);
    let base = stamp_minutes();
    let mut path = dir.join(format!("{base}.log"));
    if path.exists() {
        path = dir.join(format!("{base}_{}.log", stamp_seconds()));
    }
    if path.exists() {
        let secs = stamp_seconds();
        let mut counter = 2;
        loop {
            let candidate = dir.join(format!("{base}_{secs}_{counter}.log"));
            if !candidate.exists() || counter > 99 {
                path = candidate;
                break;
            }
            counter += 1;
        }
    }
    path
}

pub fn create_game_log() -> PathBuf {
    let path = game_log_path();
    let _ = fs::write(&path, header("game"));
    path
}

fn append_raw(path: &PathBuf, text: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(text.as_bytes());
    }
}

pub fn write(level: &str, message: &str) {
    let line = format!(
        "[{}] [{}] {}\n",
        Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
        level,
        message
    );
    append_raw(&current_path(), &line);
    if level == "error" {
        eprintln!("{message}");
    }
}

pub fn info(message: &str) {
    write("info", message);
}

pub fn warn(message: &str) {
    write("warn", message);
}

pub fn error(message: &str) {
    write("error", message);
}
