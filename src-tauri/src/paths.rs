use std::path::{Path, PathBuf};

pub fn home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

pub fn config_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| home_dir().join(".config"))
}

pub fn store_path() -> PathBuf {
    config_dir().join("st-hub").join("store.json")
}

pub fn app_data_dir() -> PathBuf {
    config_dir().join("Shinri Trial")
}

pub fn logs_dir() -> PathBuf {
    app_data_dir().join("logs")
}

pub fn host_dir_for_gmod(gmod_path: &Path) -> PathBuf {
    gmod_path
        .parent()
        .unwrap_or(gmod_path)
        .join("Shinri Trial Host")
}

pub fn gmod_cache_dir() -> PathBuf {
    app_data_dir().join("gmod")
}

/// Convert a Linux path to the `Z:\...` form expected by the Windows game build.
pub fn to_win_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if raw.len() >= 2 && raw.as_bytes()[1] == b':' {
        return raw.replace('/', "\\");
    }
    format!("Z:{}", raw.replace('/', "\\"))
}

pub fn box_candidates(exe_dir: Option<&Path>, resource_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(path) = std::env::var("ST_BOX_PATH") {
        if !path.is_empty() {
            out.push(PathBuf::from(path));
        }
    }
    if let Some(dir) = exe_dir {
        out.push(dir.join("resources/packfiles/host.shinri.box"));
        out.push(dir.join("../resources/packfiles/host.shinri.box"));
        out.push(dir.join("../share/shinri-hub/host.shinri.box"));
    }
    if let Some(dir) = resource_dir {
        out.push(dir.join("packfiles/host.shinri.box"));
        out.push(dir.join("host.shinri.box"));
    }
    out.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../resources/packfiles/host.shinri.box"),
    );
    if let Ok(cwd) = std::env::current_dir() {
        out.push(cwd.join("resources/packfiles/host.shinri.box"));
        out.push(cwd.join("../resources/packfiles/host.shinri.box"));
    }
    out
}

pub fn find_box(exe_dir: Option<&Path>, resource_dir: Option<&Path>) -> Option<PathBuf> {
    box_candidates(exe_dir, resource_dir)
        .into_iter()
        .find(|path| path.is_file())
}

pub fn icon_path(exe_dir: Option<&Path>, resource_dir: Option<&Path>) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = resource_dir {
        candidates.push(dir.join("icon.png"));
    }
    if let Some(dir) = exe_dir {
        candidates.push(dir.join("resources/icon.png"));
        candidates.push(dir.join("../resources/icon.png"));
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../resources/icon.png"));
    candidates.into_iter().find(|path| path.is_file())
}
