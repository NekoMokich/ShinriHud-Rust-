use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

use crate::store::Store;
use crate::vdf;

pub fn is_steam_directory(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let steamapps = path.join("steamapps").is_dir();
    steamapps
        && (path.join("steam.sh").is_file()
            || path.join("steamrt64").is_dir()
            || path.join("steam").is_file()
            || path.join("steam").is_dir())
}

pub fn find_steam(store: &Store) -> Option<PathBuf> {
    if let Some(path) = store.get_string("steamPath") {
        let candidate = PathBuf::from(path);
        if is_steam_directory(&candidate) {
            return Some(candidate);
        }
    }
    let home = crate::paths::home_dir();
    let candidates = [
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".steam/root"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
        PathBuf::from("/usr/share/steam"),
    ];
    candidates
        .into_iter()
        .find(|candidate| is_steam_directory(candidate))
}

pub fn is_gmod_directory(path: &Path) -> bool {
    path.is_dir()
        && path.join("garrysmod").is_dir()
        && (path.join("gmod.exe").is_file() || path.join("hl2.exe").is_file())
}

pub fn find_gmod(store: &Store) -> Option<PathBuf> {
    if let Some(path) = store.get_string("gmodPath") {
        let candidate = PathBuf::from(path);
        if is_gmod_directory(&candidate) {
            return Some(candidate);
        }
    }
    let steam = find_steam(store)?;
    let mut steamapps_dirs = vec![steam.join("steamapps")];
    steamapps_dirs.extend(read_library_folders(&steam));
    dedupe(&mut steamapps_dirs);

    for steamapps in steamapps_dirs {
        let manifest = steamapps.join("appmanifest_4000.acf");
        if let Some(installdir) = read_installdir(&manifest) {
            let candidate = steamapps.join("common").join(installdir);
            if is_gmod_directory(&candidate) {
                return Some(candidate);
            }
        }
        for name in ["GarrysMod", "Garry's Mod"] {
            let candidate = steamapps.join("common").join(name);
            if is_gmod_directory(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn dedupe(paths: &mut Vec<PathBuf>) {
    let mut seen = std::collections::HashSet::new();
    paths.retain(|path| seen.insert(path.clone()));
}

pub fn read_library_folders(steam_root: &Path) -> Vec<PathBuf> {
    let file = steam_root.join("steamapps/libraryfolders.vdf");
    let Ok(text) = fs::read_to_string(&file) else {
        return Vec::new();
    };
    let Some(Value::Object(root)) = vdf::parse(&text) else {
        return Vec::new();
    };
    let Some(Value::Object(libraries)) = root.get("libraryfolders") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (key, value) in libraries {
        if key.parse::<u32>().is_err() {
            continue;
        }
        if let Some(path) = value.get("path").and_then(Value::as_str) {
            out.push(PathBuf::from(path).join("steamapps"));
        }
    }
    out
}

fn read_installdir(manifest: &Path) -> Option<String> {
    let text = fs::read_to_string(manifest).ok()?;
    let value = vdf::parse(&text)?;
    vdf::find_string(&value, "installdir").map(|text| text.to_string())
}

pub fn betakey(gmod_path: &Path) -> String {
    let manifest = gmod_path
        .parent()
        .and_then(Path::parent)
        .map(|steamapps| steamapps.join("appmanifest_4000.acf"));
    let Some(manifest) = manifest else {
        return String::new();
    };
    let Ok(text) = fs::read_to_string(&manifest) else {
        return String::new();
    };
    let Some(value) = vdf::parse(&text) else {
        return String::new();
    };
    vdf::find_string(&value, "betakey")
        .unwrap_or("")
        .to_string()
}
