use serde_json::{Map, Value};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::log;

pub struct Store {
    path: PathBuf,
    data: Mutex<Map<String, Value>>,
}

impl Store {
    pub fn load() -> Self {
        let path = crate::paths::store_path();
        let data = match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<Value>(&raw) {
                Ok(Value::Object(map)) => map,
                _ => {
                    log::warn(&format!("store: invalid json at {}", path.display()));
                    Map::new()
                }
            },
            Err(_) => Map::new(),
        };
        Self {
            path,
            data: Mutex::new(data),
        }
    }

    pub fn get(&self, key: &str) -> Value {
        if let Ok(data) = self.data.lock() {
            if let Some(value) = data.get(key) {
                return value.clone();
            }
        }
        default_value(key).unwrap_or(Value::Null)
    }

    pub fn get_string(&self, key: &str) -> Option<String> {
        match self.get(key) {
            Value::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match self.get(key) {
            Value::Bool(value) => Some(value),
            _ => None,
        }
    }

    pub fn set(&self, key: &str, value: Value) -> Value {
        let mut data = match self.data.lock() {
            Ok(data) => data,
            Err(_) => return Value::Null,
        };
        data.insert(key.to_string(), value);
        self.save_locked(&data);
        Value::Null
    }

    fn save_locked(&self, data: &Map<String, Value>) {
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let text = match serde_json::to_string_pretty(data) {
            Ok(text) => text,
            Err(error) => {
                log::warn(&format!("store: serialize failed: {error}"));
                return;
            }
        };
        let tmp = self.path.with_extension("json.tmp");
        let result = (|| -> std::io::Result<()> {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(text.as_bytes())?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            fs::rename(&tmp, &self.path)
        })();
        if let Err(error) = result {
            log::warn(&format!("store: save failed: {error}"));
            let _ = fs::remove_file(&tmp);
        }
    }
}

fn default_value(key: &str) -> Option<Value> {
    let value = match key {
        "returnToHub" => Value::Bool(true),
        "minimizeOnJoin" => Value::Bool(true),
        "uiVolume" => serde_json::json!(0.3),
        "uiAnimations" => Value::Bool(true),
        "windowFullScreen" => Value::Bool(false),
        _ => return None,
    };
    Some(value)
}
