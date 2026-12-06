use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct ProcInfo {
    pub name: String,
    pub pid: u32,
    pub cmdline: Vec<String>,
    pub cwd: Option<PathBuf>,
}

impl ProcInfo {
    pub fn cmdline_contains(&self, needle: &str) -> bool {
        let needle = needle.to_lowercase();
        self.cmdline
            .iter()
            .any(|arg| arg.to_lowercase().contains(&needle))
    }
}

pub fn list_processes() -> Vec<ProcInfo> {
    let mut out = Vec::new();
    let entries = match fs::read_dir("/proc") {
        Ok(entries) => entries,
        Err(error) => {
            crate::log::warn(&format!("[os] /proc scan failed: {error}"));
            return out;
        }
    };
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let pid_text = file_name.to_string_lossy();
        let Ok(pid) = pid_text.parse::<u32>() else {
            continue;
        };
        let base = entry.path();
        let comm = fs::read(base.join("comm"))
            .ok()
            .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
            .unwrap_or_default();
        let cmdline_raw = fs::read(base.join("cmdline")).unwrap_or_default();
        let mut cmdline: Vec<String> = cmdline_raw
            .split(|byte| *byte == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).to_string())
            .collect();

        let mut name = comm;
        if let Some(exe_arg) = cmdline
            .iter()
            .find(|arg| arg.to_lowercase().ends_with(".exe"))
        {
            let normalized = exe_arg.replace('\\', "/");
            if let Some(last) = normalized.rsplit('/').next() {
                if !last.is_empty() {
                    name = last.to_string();
                }
            }
        }
        if name.is_empty() {
            continue;
        }
        if cmdline.is_empty() {
            cmdline = Vec::new();
        }
        let cwd = fs::read_link(base.join("cwd")).ok();
        out.push(ProcInfo {
            name,
            pid,
            cmdline,
            cwd,
        });
    }
    out
}

pub fn steam_running(processes: &[ProcInfo]) -> bool {
    processes.iter().any(|process| {
        let name = process.name.to_lowercase();
        name == "steam" || name == "steamwebhelper" || name == "steam.exe"
    })
}
