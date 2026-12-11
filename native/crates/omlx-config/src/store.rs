// SPDX-License-Identifier: Apache-2.0
//! Reading and writing `settings.json` under a base directory.
//!
//! Deviation: when `settings.json` cannot be read, or a corrupt one cannot be
//! renamed aside, `load` fails closed with `ConfigError::Io` naming that path;
//! Python logs and continues with defaults.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::ConfigError;
use crate::pyjson::{self, Map, Value};
use crate::settings::{Loaded, Settings};

/// File name of the settings document inside the base directory.
pub const SETTINGS_FILE: &str = "settings.json";

/// `Path(text).expanduser().resolve()` with `strict=False`.
pub fn resolve_path(text: &str) -> PathBuf {
    let expanded = match (text.strip_prefix('~'), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            PathBuf::from(format!("{}{rest}", home.to_string_lossy()))
        }
        _ => PathBuf::from(text),
    };
    let absolute = if expanded.is_absolute() {
        expanded
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&expanded))
            .unwrap_or(expanded)
    };
    let mut out = PathBuf::from("/");
    for component in absolute.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(name) => {
                let candidate = out.join(name);
                out = fs::canonicalize(&candidate).unwrap_or(candidate);
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    out
}

fn dir_setting(value: &Value) -> Option<PathBuf> {
    value.truthy().then(|| resolve_path(&value.py_str()))
}

impl Settings {
    /// `LoggingSettings.get_log_dir`.
    pub fn log_dir(&self, base: &Path) -> PathBuf {
        dir_setting(self.logging.0.get("log_dir")).unwrap_or_else(|| base.join("logs"))
    }

    /// `CacheSettings.get_ssd_cache_dir`.
    pub fn ssd_cache_dir(&self, base: &Path) -> PathBuf {
        dir_setting(&self.cache.ssd_cache_dir).unwrap_or_else(|| base.join("cache"))
    }

    /// `ModelSettings.get_model_dirs`.
    pub fn model_dirs(&self, base: &Path) -> Vec<PathBuf> {
        if let Value::List(dirs) = &self.model.model_dirs
            && !dirs.is_empty()
        {
            return dirs.iter().map(|d| resolve_path(&d.py_str())).collect();
        }
        match dir_setting(&self.model.model_dir) {
            Some(dir) => vec![dir],
            None => vec![base.join("models")],
        }
    }

    /// `GlobalSettings.ensure_directories`. Returns the SSD cache directory when
    /// it is not the default one and cannot be created.
    pub fn ensure_directories(&mut self, base: &Path) -> Result<Option<PathBuf>, ConfigError> {
        for dir in [base.to_path_buf(), self.log_dir(base)] {
            fs::create_dir_all(&dir).map_err(|e| ConfigError::io(&dir, e))?;
        }
        let cache_dir = self.ssd_cache_dir(base);
        let mut unavailable = None;
        if let Err(err) = fs::create_dir_all(&cache_dir) {
            if cache_dir == base.join("cache") {
                return Err(ConfigError::io(&cache_dir, err));
            }
            unavailable = Some(cache_dir);
        }
        let dirs = self.model_dirs(base);
        for dir in &dirs {
            let _ = fs::create_dir_all(dir);
        }
        self.model.model_dirs = Value::List(
            dirs.iter()
                .map(|d| Value::Str(d.to_string_lossy().into_owned()))
                .collect(),
        );
        self.model.model_dir = Value::Null;
        Ok(unavailable)
    }

    /// `GlobalSettings.save`.
    pub fn save(&mut self, base: &Path) -> Result<(), ConfigError> {
        self.ensure_directories(base)?;
        write_document(base, &self.to_value()?)
    }
}

/// `GlobalSettings._save_data`: `json.dump(indent=2)` into
/// `settings.json.<pid>.tmp` with mode 0600, fsync, then rename over the file.
pub fn write_document(base: &Path, document: &Value) -> Result<(), ConfigError> {
    let target = base.join(SETTINGS_FILE);
    let temp = base.join(format!("{SETTINGS_FILE}.{}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(pyjson::dumps_indent2(document).as_bytes())?;
        file.sync_all()?;
        fs::rename(&temp, &target)
    })();
    result.map_err(|err| {
        let _ = fs::remove_file(&temp);
        ConfigError::io(&target, err)
    })
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// `settings.json.corrupt-YYYYmmdd-HHMMSS` for a time in seconds since the epoch (UTC).
pub fn quarantine_name(unix_seconds: i64) -> String {
    let (days, secs) = (
        unix_seconds.div_euclid(86_400),
        unix_seconds.rem_euclid(86_400),
    );
    let (y, m, d) = civil_from_days(days);
    format!(
        "{SETTINGS_FILE}.corrupt-{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

/// `GlobalSettings.load`: defaults when the file is missing; a file that is not
/// JSON is renamed to its quarantine name and the defaults are used.
pub fn load(base: &Path) -> Result<Settings, ConfigError> {
    let path = base.join(SETTINGS_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
        Err(err) => return Err(ConfigError::io(&path, err)),
    };
    match Settings::load_text(&text)? {
        Loaded::Parsed(settings) => Ok(settings),
        Loaded::Corrupt(settings) => {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let backup = base.join(quarantine_name(now));
            fs::rename(&path, &backup).map_err(|e| ConfigError::io(&path, e))?;
            Ok(settings)
        }
    }
}

fn read_document(base: &Path) -> Result<Map, ConfigError> {
    let path = base.join(SETTINGS_FILE);
    if !path.exists() {
        return Ok(Map::new());
    }
    match pyjson::parse(&fs::read_to_string(&path).map_err(|e| ConfigError::io(&path, e))?)? {
        Value::Dict(map) => Ok(map),
        other => Err(ConfigError::value(
            SETTINGS_FILE,
            format!("'{}' object is not a mapping", other.type_name()),
        )),
    }
}

fn section_mut<'a>(root: &'a mut Map, section: &str) -> Result<&'a mut Map, ConfigError> {
    match root
        .entry(section.to_string())
        .or_insert_with(|| Value::Dict(Map::new()))
    {
        Value::Dict(map) => Ok(map),
        other => Err(ConfigError::value(
            section,
            format!("'{}' object is not a mapping", other.type_name()),
        )),
    }
}

/// `GlobalSettings.ensure_inference_auth_setting`: adds
/// `auth.allow_unauthenticated_inference = false` when the key is absent.
pub fn ensure_inference_auth_setting(base: &Path) -> Result<(), ConfigError> {
    let mut root = read_document(base)?;
    let auth = section_mut(&mut root, "auth")?;
    if auth.contains_key("allow_unauthenticated_inference") {
        return Ok(());
    }
    auth.insert("allow_unauthenticated_inference".into(), Value::Bool(false));
    fs::create_dir_all(base).map_err(|e| ConfigError::io(base, e))?;
    write_document(base, &Value::Dict(root))
}

/// `GlobalSettings.save_setting` on the file: sets one key and keeps the rest.
pub fn save_setting(
    base: &Path,
    section: &str,
    key: &str,
    value: Value,
) -> Result<(), ConfigError> {
    let mut root = read_document(base)?;
    section_mut(&mut root, section)?.insert(key.to_string(), value);
    write_document(base, &Value::Dict(root))
}
