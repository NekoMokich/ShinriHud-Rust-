use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use crate::log;

pub struct Api {
    client: reqwest::Client,
    cache: Mutex<Option<String>>,
    generation: AtomicU64,
}

impl Api {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .user_agent(format!("ShinriHub/{}", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            client,
            cache: Mutex::new(None),
            generation: AtomicU64::new(0),
        }
    }

    pub fn reset(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut cache) = self.cache.lock() {
            *cache = None;
        }
    }

    pub fn cached(&self) -> Option<String> {
        self.cache.lock().ok().and_then(|cache| cache.clone())
    }

    pub async fn check_health(&self, region: &str) -> Option<String> {
        let generation = self.generation.load(Ordering::SeqCst);
        for base in bases_for(region) {
            if generation != self.generation.load(Ordering::SeqCst) {
                return self.cached();
            }
            let url = format!("{}/health", base.trim_end_matches('/'));
            match self
                .client
                .get(&url)
                .header("accept", "application/json")
                .send()
                .await
            {
                Ok(response) => match response.json::<Value>().await {
                    Ok(value) => {
                        if value.get("success").and_then(Value::as_bool) == Some(true) {
                            if generation == self.generation.load(Ordering::SeqCst) {
                                if let Ok(mut cache) = self.cache.lock() {
                                    *cache = Some(base.clone());
                                }
                                return Some(base);
                            }
                            return self.cached();
                        }
                        log_api_error(&url, &value);
                    }
                    Err(error) => {
                        log::warn(&format!("[st-api] {url} invalid response: {error}"));
                    }
                },
                Err(error) => {
                    log::warn(&format!("[st-api] {url} exception: {error}"));
                }
            }
        }
        if generation == self.generation.load(Ordering::SeqCst) {
            if let Ok(mut cache) = self.cache.lock() {
                *cache = None;
            }
        }
        if generation != self.generation.load(Ordering::SeqCst) {
            return self.cached();
        }
        None
    }

    pub async fn get(&self, region: &str, path: &str) -> Option<Value> {
        let mut base = self.cached();
        if base.is_none() {
            base = self.check_health(region).await;
        }
        let base = base?;
        let url = format!(
            "{}/{}",
            base.trim_end_matches('/'),
            path.trim_start_matches('/')
        );
        match self
            .client
            .get(&url)
            .header("accept", "application/json")
            .send()
            .await
        {
            Ok(response) => match response.json::<Value>().await {
                Ok(value) => {
                    if value.get("success").and_then(Value::as_bool) == Some(false) {
                        log_api_error(&url, &value);
                    }
                    Some(value)
                }
                Err(error) => {
                    log::warn(&format!("[st-api] GET {url} invalid response: {error}"));
                    None
                }
            },
            Err(error) => {
                log::warn(&format!("[st-api] GET {url} exception: {error}"));
                None
            }
        }
    }
}

pub fn bases_for(region: &str) -> Vec<String> {
    match region {
        "eu" => vec!["https://api.shinri-trial.com".to_string()],
        _ => vec![
            "https://api.shinri.red".to_string(),
            "https://api-fb1.shinri.red".to_string(),
        ],
    }
}

fn log_api_error(url: &str, value: &Value) {
    if let Some(error) = value.get("error") {
        let code = error.get("code").and_then(Value::as_str).unwrap_or("");
        let message = error.get("message").and_then(Value::as_str).unwrap_or("");
        log::warn(&format!("[st-api] {url} API error {code}: {message}"));
    } else {
        log::warn(&format!("[st-api] {url} API error"));
    }
}

pub fn detect_region_blocking() -> String {
    let locale = crate::locale::system_locale();
    let client = match reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(4))
        .build()
    {
        Ok(client) => client,
        Err(_) => return region_from_locale(&locale, "RU"),
    };
    let country = client
        .get("https://ipinfo.io/country")
        .header("accept", "text/plain")
        .send()
        .ok()
        .and_then(|response| response.text().ok())
        .map(|text| text.trim().to_uppercase())
        .filter(|text| text.len() == 2 && text.chars().all(|ch| ch.is_ascii_alphabetic()))
        .unwrap_or_else(|| "RU".to_string());
    let region = region_from_locale(&locale, &country);
    log::info(&format!(
        "[region] detected {region} (lang={locale}, country={country})"
    ));
    region
}

pub fn region_from_locale(locale: &str, country: &str) -> String {
    let language = locale
        .to_lowercase()
        .replace('_', "-")
        .split('-')
        .next()
        .unwrap_or("")
        .to_string();
    let cis_languages = [
        "az", "be", "hy", "kk", "ky", "ru", "tg", "tk", "uk", "uz",
    ];
    let cis_countries = [
        "AM", "AZ", "BY", "KG", "KZ", "MD", "RU", "TJ", "TM", "UA", "UZ",
    ];
    if cis_languages.contains(&language.as_str())
        || cis_countries.contains(&country.trim().to_uppercase().as_str())
    {
        "cis".to_string()
    } else {
        "eu".to_string()
    }
}
