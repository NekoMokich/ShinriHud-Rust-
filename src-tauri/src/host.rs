use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;
use xz2::read::XzDecoder;
use xz2::stream::Stream;

use crate::log;

const MAGIC: &[u8; 8] = b"SHINRIBX";
const VERSION: u16 = 1;
const HEADER_SIZE: usize = 44;
const LAYOUT_VERSION: u32 = 16;
const HOST_MARKER: &str = ".st-host.json";
const STUB_NAME: &str = "shinri-trial.exe";

#[derive(Clone, Debug)]
pub struct BoxFile {
    pub path: String,
    pub size: u64,
    // Byte offset inside the box file (kept for debugging/verification).
    #[allow(dead_code)]
    pub offset: u64,
    pub sha256: String,
}

#[derive(Clone, Debug)]
pub struct BoxMeta {
    pub payload_off: u64,
    pub payload_len: u64,
    pub uncompressed_size: u64,
    pub files: Vec<BoxFile>,
    pub fingerprint: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct HostMarker {
    pub layout_version: u32,
    pub arch: String,
    pub gmod_path: String,
    pub box_fingerprint: String,
    pub box_size: u64,
    pub box_mtime_ms: i64,
    pub lua_mode: String,
}

pub struct HostPaths {
    pub host_dir: PathBuf,
    pub stub_path: PathBuf,
    pub client_dll: PathBuf,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexFile {
    path: String,
    size: u64,
    #[allow(dead_code)]
    offset: u64,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexRoot {
    #[allow(dead_code)]
    algo: String,
    uncompressed_size: u64,
    files: Vec<IndexFile>,
}

struct Header {
    index_off: u64,
    index_len: u64,
    payload_off: u64,
    payload_len: u64,
}

pub fn ensure_host(gmod_path: &Path, box_path: &Path) -> Result<HostPaths, String> {
    let host_dir = crate::paths::host_dir_for_gmod(gmod_path);
    let mut marker = read_marker(&host_dir);

    if !marker
        .as_ref()
        .map(|marker| valid_marker(marker, gmod_path, &host_dir))
        .unwrap_or(false)
    {
        log::info(&format!(
            "[gmod] creating host staging at {}",
            host_dir.display()
        ));
        if host_dir.exists() {
            fs::remove_dir_all(&host_dir)
                .map_err(|error| format!("failed to remove host staging: {error}"))?;
        }
        create_host_base(gmod_path, &host_dir)?;
        marker = None;
    }

    let meta = read_box_meta(box_path).map_err(resources_error)?;
    let box_size = fs::metadata(box_path)
        .map_err(|error| format!("RESOURCES_INTEGRITY: {error}"))?
        .len();
    let box_mtime_ms = mtime_ms(box_path)?;

    // If the box content (fingerprint + size) has not changed we can trust the
    // existing host files and avoid re-hashing the whole staging directory.
    let skip_hash = marker
        .as_ref()
        .map(|marker| {
            !marker.box_fingerprint.is_empty()
                && marker.box_size == box_size
                && marker.box_fingerprint == meta.fingerprint
        })
        .unwrap_or(false);

    let stale = list_stale(&meta, &host_dir, skip_hash);
    if !stale.is_empty() {
        log::info(&format!("[gmod] extracting {} host files", stale.len()));
        extract_stale(box_path, &meta, &host_dir, &stale).map_err(|error| {
            if error == "DISK_FULL" {
                error
            } else {
                format!("RESOURCES_INTEGRITY: {error}")
            }
        })?;
    }

    let new_marker = HostMarker {
        layout_version: LAYOUT_VERSION,
        arch: "x64".to_string(),
        gmod_path: stored_path(gmod_path),
        box_fingerprint: meta.fingerprint,
        box_size,
        box_mtime_ms,
        lua_mode: "box".to_string(),
    };
    write_marker(&host_dir, &new_marker)?;

    overlay_host(gmod_path, &host_dir)?;

    let stub_path = host_dir.join("bin/win64").join(STUB_NAME);
    if !stub_path.is_file() {
        return Err(format!("staged stub missing at {}", stub_path.display()));
    }
    let client_dll = host_dir.join("bin/win64/shinri.dll");
    if !client_dll.is_file() {
        return Err("shinri.dll not found".to_string());
    }

    Ok(HostPaths {
        host_dir,
        stub_path,
        client_dll,
    })
}

pub fn read_box_meta(box_path: &Path) -> Result<BoxMeta, String> {
    let mut file = File::open(box_path).map_err(|error| error.to_string())?;
    let mut header_bytes = [0u8; HEADER_SIZE];
    file.read_exact(&mut header_bytes)
        .map_err(|error| format!("truncated shinri.box header: {error}"))?;
    if &header_bytes[0..8] != MAGIC {
        return Err("not a shinri.box".to_string());
    }
    let version = u16::from_le_bytes([header_bytes[8], header_bytes[9]]);
    if version != VERSION {
        return Err(format!("unsupported shinri.box version {version}"));
    }
    let header = Header {
        index_off: u64::from_le_bytes(header_bytes[12..20].try_into().unwrap()),
        index_len: u64::from_le_bytes(header_bytes[20..28].try_into().unwrap()),
        payload_off: u64::from_le_bytes(header_bytes[28..36].try_into().unwrap()),
        payload_len: u64::from_le_bytes(header_bytes[36..44].try_into().unwrap()),
    };
    let index_len = usize::try_from(header.index_len)
        .map_err(|_| "shinri.box index too large".to_string())?;
    if index_len == 0 || index_len > 64 * 1024 * 1024 {
        return Err("invalid shinri.box index size".to_string());
    }
    let mut index_bytes = vec![0u8; index_len];
    file.seek(SeekFrom::Start(header.index_off))
        .map_err(|error| error.to_string())?;
    file.read_exact(&mut index_bytes)
        .map_err(|error| format!("truncated shinri.box index: {error}"))?;
    let index: IndexRoot = serde_json::from_slice(&index_bytes)
        .map_err(|error| format!("invalid shinri.box index: {error}"))?;
    let mut files = Vec::with_capacity(index.files.len());
    for file in index.files {
        files.push(BoxFile {
            size: file.size,
            path: normalize_host_path(&file.path)?,
            offset: file.offset,
            sha256: file.sha256,
        });
    }
    let fingerprint = sha256_file(box_path)?;
    Ok(BoxMeta {
        payload_off: header.payload_off,
        payload_len: header.payload_len,
        uncompressed_size: index.uncompressed_size,
        files,
        fingerprint,
    })
}

fn valid_marker(marker: &HostMarker, gmod_path: &Path, host_dir: &Path) -> bool {
    marker.layout_version == LAYOUT_VERSION
        && marker.arch == "x64"
        && marker.gmod_path == stored_path(gmod_path)
        && host_dir.join("bin/win64").is_dir()
        && host_dir.join("garrysmod").is_dir()
        && host_dir.join("bin/win64").join(STUB_NAME).is_file()
}

fn stored_path(path: &Path) -> String {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    absolute.to_string_lossy().to_string()
}

fn read_marker(host_dir: &Path) -> Option<HostMarker> {
    let text = fs::read_to_string(host_dir.join(HOST_MARKER)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_marker(host_dir: &Path, marker: &HostMarker) -> Result<(), String> {
    let text = serde_json::to_string(marker).map_err(|error| error.to_string())?;
    fs::write(host_dir.join(HOST_MARKER), format!("{text}\n"))
        .map_err(|error| format!("failed to write host marker: {error}"))
}

fn mtime_ms(path: &Path) -> Result<i64, String> {
    let modified = fs::metadata(path)
        .map_err(|error| error.to_string())?
        .modified()
        .map_err(|error| error.to_string())?;
    Ok(modified
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0))
}

fn resources_error(error: String) -> String {
    if error.starts_with("RESOURCES_INTEGRITY") {
        error
    } else {
        format!("RESOURCES_INTEGRITY: {error}")
    }
}

pub fn normalize_host_path(raw: &str) -> Result<String, String> {
    let path = raw.replace('\\', "/");
    let path = path.trim_start_matches('/');
    if path.is_empty() || path.contains('\0') {
        return Err(format!("invalid shinri.box path: {raw}"));
    }
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(format!("invalid shinri.box path: {raw}"));
        }
    }
    Ok(path.to_string())
}

fn host_dest(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel = normalize_host_path(rel)?;
    let mut dest = root.to_path_buf();
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(format!("invalid shinri.box path: {rel}"));
        }
        dest.push(part);
    }
    let mut check = PathBuf::new();
    for component in dest.components() {
        match component {
            Component::ParentDir => {
                return Err(format!("shinri.box path escapes host: {rel}"));
            }
            other => check.push(other.as_os_str()),
        }
    }
    if !check.starts_with(root) {
        return Err(format!("shinri.box path escapes host: {rel}"));
    }
    Ok(dest)
}

fn list_stale(meta: &BoxMeta, dest_root: &Path, skip_hash: bool) -> Vec<String> {
    let mut stale = Vec::new();
    for file in &meta.files {
        let Ok(dest) = host_dest(dest_root, &file.path) else {
            stale.push(file.path.clone());
            continue;
        };
        let Ok(info) = fs::metadata(&dest) else {
            stale.push(file.path.clone());
            continue;
        };
        if !info.is_file() || info.len() != file.size {
            stale.push(file.path.clone());
            continue;
        }
        if skip_hash {
            continue;
        }
        match sha256_file(&dest) {
            Ok(hash) if hash == file.sha256 => {}
            _ => stale.push(file.path.clone()),
        }
    }
    stale
}

fn extract_stale(
    box_path: &Path,
    meta: &BoxMeta,
    dest_root: &Path,
    stale: &[String],
) -> Result<(), String> {
    if stale.is_empty() {
        return Ok(());
    }
    let stale_set: HashSet<&str> = stale.iter().map(String::as_str).collect();
    let file = File::open(box_path).map_err(|error| error.to_string())?;
    let mut file = file;
    file.seek(SeekFrom::Start(meta.payload_off))
        .map_err(|error| error.to_string())?;
    let take = file.take(meta.payload_len);
    let stream = Stream::new_lzma_decoder(u64::MAX)
        .map_err(|error| format!("lzma decoder init failed: {error}"))?;
    let mut decoder = std::io::BufReader::with_capacity(1024 * 1024, XzDecoder::new_stream(take, stream));
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut total = 0u64;

    for entry in &meta.files {
        let should_write = stale_set.contains(entry.path.as_str());
        let dest = if should_write {
            Some(host_dest(dest_root, &entry.path)?)
        } else {
            None
        };
        let mut writer = if let Some(dest) = dest.as_ref() {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(io_error)?;
            }
            Some(
                OpenOptions::new()
                    .create(true)
                    .truncate(true)
                    .write(true)
                    .open(dest)
                    .map_err(io_error)?,
            )
        } else {
            None
        };
        let mut hasher = Sha256::new();
        let mut left = entry.size;
        while left > 0 {
            let take = left.min(buffer.len() as u64) as usize;
            decoder
                .read_exact(&mut buffer[..take])
                .map_err(|error| format!("truncated shinri.box payload: {error}"))?;
            if let Some(writer) = writer.as_mut() {
                writer.write_all(&buffer[..take]).map_err(io_error)?;
                hasher.update(&buffer[..take]);
            }
            left -= take as u64;
            total += take as u64;
        }
        if let Some(mut writer) = writer {
            writer.flush().map_err(io_error)?;
            drop(writer);
            let digest = format!("{:x}", hasher.finalize());
            if digest != entry.sha256 {
                if let Some(dest) = dest.as_ref() {
                    let _ = fs::remove_file(dest);
                }
                return Err(format!("sha256 mismatch after extract: {}", entry.path));
            }
        }
    }

    if total != meta.uncompressed_size {
        return Err(format!(
            "shinri.box payload size mismatch: got {total}, expected {}",
            meta.uncompressed_size
        ));
    }
    Ok(())
}

fn io_error(error: std::io::Error) -> String {
    if error.raw_os_error() == Some(28) {
        "DISK_FULL".to_string()
    } else {
        error.to_string()
    }
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn create_host_base(gmod_path: &Path, host_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(host_dir).map_err(io_error)?;
    fs::write(host_dir.join("steam_appid.txt"), "4000").map_err(io_error)?;
    fs::create_dir_all(host_dir.join("bin")).map_err(io_error)?;
    fs::create_dir_all(host_dir.join("crashes")).map_err(io_error)?;

    let platform = gmod_path.join("platform");
    let sourceengine = gmod_path.join("sourceengine");
    if !platform.is_dir() {
        return Err("GMod root missing platform/ for host junctions".to_string());
    }
    if !sourceengine.is_dir() {
        return Err("GMod root missing sourceengine/ for host junctions".to_string());
    }
    symlink_replace(&platform, &host_dir.join("platform"))?;
    symlink_replace(&sourceengine, &host_dir.join("sourceengine"))?;

    overlay_tr(gmod_path, host_dir)?;
    copy_cl_db(gmod_path, host_dir);
    Ok(())
}

fn overlay_tr(gmod_path: &Path, host_dir: &Path) -> Result<(), String> {
    let gmod = gmod_path.join("garrysmod");
    if !gmod.is_dir() {
        return Err("GMod root missing garrysmod/".to_string());
    }
    let host_gmod = host_dir.join("garrysmod");
    fs::create_dir_all(&host_gmod).map_err(io_error)?;
    fs::create_dir_all(host_gmod.join("addons")).map_err(io_error)?;
    fs::create_dir_all(host_gmod.join("cache/lua")).map_err(io_error)?;

    link_dir(&gmod.join("data"), &host_gmod.join("data"))?;
    if gmod.join("cfg").is_dir() {
        link_dir(&gmod.join("cfg"), &host_gmod.join("cfg"))?;
    }
    if gmod.join("settings").is_dir() {
        link_dir(&gmod.join("settings"), &host_gmod.join("settings"))?;
    }
    link_workshop_cache(gmod_path, host_dir)?;

    let source_resource = gmod.join("resource");
    let dest_resource = host_gmod.join("resource");
    if source_resource.is_dir() {
        copy_dir(&source_resource, &dest_resource)?;
    } else {
        fs::create_dir_all(&dest_resource).map_err(io_error)?;
    }

    let top_files = top_level_files();
    let entries = fs::read_dir(&gmod).map_err(io_error)?;
    for entry in entries.flatten() {
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if !top_files.iter().any(|item| item.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let source = entry.path();
        let dest = host_gmod.join(&name);
        if name.eq_ignore_ascii_case("gameinfo.txt") {
            fs::copy(&source, &dest).map_err(io_error)?;
        } else {
            hardlink_or_copy(&source, &dest)?;
        }
    }
    Ok(())
}

fn overlay_host(gmod_path: &Path, host_dir: &Path) -> Result<(), String> {
    link_workshop_cache(gmod_path, host_dir)?;
    let text = gmod_path.to_string_lossy().to_string();
    let target = host_dir.join("bin/win64/st_gmod_root.txt");
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(io_error)?;
    }
    fs::write(&target, text).map_err(io_error)?;
    Ok(())
}

fn top_level_files() -> [&'static str; 10] {
    [
        "fallbacks_000.vpk",
        "fallbacks_dir.vpk",
        "gameinfo.txt",
        "GameState.txt",
        "garrysmod_000.vpk",
        "garrysmod_001.vpk",
        "garrysmod_002.vpk",
        "garrysmod_dir.vpk",
        "steam.inf",
        "mn.db",
    ]
}

fn link_workshop_cache(gmod_path: &Path, host_dir: &Path) -> Result<(), String> {
    let source = gmod_path.join("garrysmod/cache/workshop");
    let host_cache = host_dir.join("garrysmod/cache");
    fs::create_dir_all(&host_cache).map_err(io_error)?;
    fs::create_dir_all(&source).map_err(io_error)?;
    let dest = host_cache.join("workshop");
    if fs::symlink_metadata(&dest).is_err() {
        symlink_replace(&source, &dest)?;
    }
    Ok(())
}

fn copy_cl_db(gmod_path: &Path, host_dir: &Path) {
    let cache = crate::paths::gmod_cache_dir();
    let source_dir = if cache.join("cl.db").is_file() {
        cache
    } else {
        gmod_path.join("garrysmod")
    };
    let dest_dir = host_dir.join("garrysmod");
    let _ = fs::create_dir_all(&dest_dir);
    for name in ["cl.db", "cl.db-wal", "cl.db-shm", "cl.db-journal"] {
        let source = source_dir.join(name);
        if source.is_file() {
            if let Err(error) = fs::copy(&source, dest_dir.join(name)) {
                log::warn(&format!("[gmod] failed to copy {name}: {error}"));
            }
        }
    }
}

fn symlink_replace(source: &Path, dest: &Path) -> Result<(), String> {
    if fs::symlink_metadata(dest).is_ok() {
        if dest.is_dir() && !fs::symlink_metadata(dest).map(|meta| meta.file_type().is_symlink()).unwrap_or(false) {
            fs::remove_dir_all(dest).map_err(io_error)?;
        } else {
            fs::remove_file(dest).map_err(io_error)?;
        }
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(io_error)?;
    }
    std::os::unix::fs::symlink(source, dest).map_err(io_error)
}

fn link_dir(source: &Path, dest: &Path) -> Result<(), String> {
    if fs::symlink_metadata(dest).is_ok() {
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(io_error)?;
    }
    std::os::unix::fs::symlink(source, dest).map_err(io_error)
}

fn hardlink_or_copy(source: &Path, dest: &Path) -> Result<(), String> {
    let _ = fs::remove_file(dest);
    if fs::hard_link(source, dest).is_ok() {
        return Ok(());
    }
    if let Err(error) = fs::copy(source, dest) {
        let mapped = io_error(error);
        if mapped == "DISK_FULL" {
            return Err(mapped);
        }
        log::warn(&format!(
            "[gmod] copy failed {} -> {}: {mapped}",
            source.display(),
            dest.display()
        ));
        return Err(mapped);
    }
    Ok(())
}

fn copy_dir(source: &Path, dest: &Path) -> Result<(), String> {
    if !source.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dest).map_err(io_error)?;
    for entry in fs::read_dir(source).map_err(io_error)?.flatten() {
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        let target = dest.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target).map_err(io_error)?;
        }
    }
    Ok(())
}

