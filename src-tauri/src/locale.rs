use std::path::PathBuf;

pub fn system_locale() -> String {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
        if let Ok(value) = std::env::var(key) {
            let first = value.split(':').next().unwrap_or("").trim();
            if !first.is_empty() {
                return first.to_string();
            }
        }
    }
    "en".to_string()
}

pub fn language_code() -> String {
    let raw = system_locale();
    let base = raw
        .to_lowercase()
        .replace('_', "-")
        .split('-')
        .next()
        .unwrap_or("")
        .to_string();
    match base.as_str() {
        "ru" | "en" | "fr" => base,
        _ => "en".to_string(),
    }
}

pub fn is_supported(code: &str) -> bool {
    matches!(code, "ru" | "en" | "fr")
}

pub fn app_name() -> &'static str {
    "Shinri Hub"
}

pub fn tray_labels(code: &str) -> (&'static str, &'static str) {
    match code {
        "ru" => ("Показать", "Выход"),
        "fr" => ("Afficher", "Quitter"),
        _ => ("Show", "Quit"),
    }
}

pub fn shortcut_description(code: &str) -> &'static str {
    match code {
        "ru" => "Хаб Garry's Mod от Shinri Trial",
        "fr" => "Hub Garry's Mod par Shinri Trial",
        _ => "Garry's Mod Hub by Shinri Trial",
    }
}

pub fn desktop_dir() -> PathBuf {
    dirs::desktop_dir().unwrap_or_else(crate::paths::home_dir)
}
