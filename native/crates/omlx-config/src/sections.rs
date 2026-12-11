// SPDX-License-Identifier: Apache-2.0
//! The sections of `settings.json`, ported from the dataclasses in
//! `omlx/settings.py`. Fields keep the raw JSON value wherever Python keeps
//! the raw value, so a round trip writes back exactly what Python writes.

use crate::error::ConfigError;
use crate::pyconv::{py_float, py_int};
use crate::pyjson::{Map, Value};

fn section<'a>(name: &str, data: &'a Value) -> Result<&'a Map, ConfigError> {
    data.as_dict().ok_or_else(|| {
        ConfigError::value(
            name,
            format!("'{}' object has no attribute 'get'", data.type_name()),
        )
    })
}

fn get(data: &Map, key: &str, default: Value) -> Value {
    data.get(key).cloned().unwrap_or(default)
}

fn get_null(data: &Map, key: &str) -> Value {
    get(data, key, Value::Null)
}

fn float_of(name: &str, key: &str, value: &Value) -> Result<f64, ConfigError> {
    py_float(value).map_err(|m| ConfigError::value(format!("{name}.{key}"), m))
}

fn str_value(s: &str) -> Value {
    Value::Str(s.to_string())
}

fn dict<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Dict(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

/// `ServerSettings`.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerSettings {
    pub host: String,
    pub port: Value,
    pub log_level: Value,
    pub cors_origins: Value,
    pub server_aliases: Value,
    pub sse_keepalive_mode: Value,
    pub auto_start_on_launch: Value,
    pub burst_decode_mode: Value,
    pub preserve_mid_system_cache: Value,
    pub distributed_inference_enabled: Value,
    pub max_audio_upload_size: Value,
    pub max_image_upload_size: Value,
    pub max_request_body_size: Value,
    pub max_image_side_length: Value,
    pub gpu_keep_warm_interval: f64,
    pub gpu_keep_warm_idle_window: f64,
    pub front_door: Value,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: Value::Int(8000),
            log_level: str_value("info"),
            cors_origins: Value::List(vec![str_value("*")]),
            server_aliases: Value::List(vec![]),
            sse_keepalive_mode: str_value("chunk"),
            auto_start_on_launch: Value::Bool(true),
            burst_decode_mode: str_value("balanced"),
            preserve_mid_system_cache: Value::Bool(true),
            distributed_inference_enabled: Value::Bool(false),
            max_audio_upload_size: str_value("100MB"),
            max_image_upload_size: str_value("50MB"),
            max_request_body_size: str_value("512MB"),
            max_image_side_length: Value::Int(2048),
            gpu_keep_warm_interval: 0.5,
            gpu_keep_warm_idle_window: 300.0,
            front_door: str_value("python"),
        }
    }
}

impl ServerSettings {
    /// `ServerSettings.from_dict`.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let d = section("server", data)?;
        let host = match d.get("host").or_else(|| d.get("bind_address")) {
            None => "127.0.0.1".to_string(),
            Some(Value::List(items)) => {
                let mut parts = Vec::with_capacity(items.len());
                for item in items {
                    let Value::Str(s) = item else {
                        return Err(ConfigError::value(
                            "server.host",
                            format!(
                                "sequence item {}: expected str instance, {} found",
                                parts.len(),
                                item.type_name()
                            ),
                        ));
                    };
                    parts.push(s.as_str());
                }
                parts.join(", ")
            }
            Some(other) => other.py_str(),
        };
        Ok(Self {
            host,
            port: get(d, "port", Value::Int(8000)),
            log_level: get(d, "log_level", str_value("info")),
            cors_origins: get(d, "cors_origins", Value::List(vec![str_value("*")])),
            server_aliases: get(d, "server_aliases", Value::List(vec![])),
            sse_keepalive_mode: get(d, "sse_keepalive_mode", str_value("chunk")),
            auto_start_on_launch: get(d, "auto_start_on_launch", Value::Bool(true)),
            burst_decode_mode: get(d, "burst_decode_mode", str_value("balanced")),
            preserve_mid_system_cache: get(d, "preserve_mid_system_cache", Value::Bool(true)),
            distributed_inference_enabled: get(
                d,
                "distributed_inference_enabled",
                Value::Bool(false),
            ),
            max_audio_upload_size: get(d, "max_audio_upload_size", str_value("100MB")),
            max_image_upload_size: get(d, "max_image_upload_size", str_value("50MB")),
            max_request_body_size: get(d, "max_request_body_size", str_value("512MB")),
            max_image_side_length: get(d, "max_image_side_length", Value::Int(2048)),
            gpu_keep_warm_interval: float_of(
                "server",
                "gpu_keep_warm_interval",
                &get(d, "gpu_keep_warm_interval", Value::Float(0.5)),
            )?,
            gpu_keep_warm_idle_window: float_of(
                "server",
                "gpu_keep_warm_idle_window",
                &get(d, "gpu_keep_warm_idle_window", Value::Float(300.0)),
            )?,
            front_door: get(d, "front_door", str_value("python")),
        })
    }

    /// `ServerSettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        dict([
            ("host", Value::Str(self.host.clone())),
            ("port", self.port.clone()),
            ("log_level", self.log_level.clone()),
            ("cors_origins", self.cors_origins.clone()),
            ("server_aliases", self.server_aliases.clone()),
            ("sse_keepalive_mode", self.sse_keepalive_mode.clone()),
            ("auto_start_on_launch", self.auto_start_on_launch.clone()),
            ("burst_decode_mode", self.burst_decode_mode.clone()),
            (
                "preserve_mid_system_cache",
                self.preserve_mid_system_cache.clone(),
            ),
            (
                "distributed_inference_enabled",
                self.distributed_inference_enabled.clone(),
            ),
            ("max_audio_upload_size", self.max_audio_upload_size.clone()),
            ("max_image_upload_size", self.max_image_upload_size.clone()),
            ("max_request_body_size", self.max_request_body_size.clone()),
            ("max_image_side_length", self.max_image_side_length.clone()),
            (
                "gpu_keep_warm_interval",
                Value::Float(self.gpu_keep_warm_interval),
            ),
            (
                "gpu_keep_warm_idle_window",
                Value::Float(self.gpu_keep_warm_idle_window),
            ),
            ("front_door", self.front_door.clone()),
        ])
    }
}

/// `ModelSettings` (the global `model` section, not per-model settings).
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSection {
    pub model_dirs: Value,
    pub model_dir: Value,
    pub model_fallback: Value,
    pub hide_helper_models: Value,
    pub single_model_mode: Value,
}

impl Default for ModelSection {
    fn default() -> Self {
        Self {
            model_dirs: Value::List(vec![]),
            model_dir: Value::Null,
            model_fallback: Value::Bool(false),
            hide_helper_models: Value::Bool(false),
            single_model_mode: Value::Bool(false),
        }
    }
}

impl ModelSection {
    /// `ModelSettings.from_dict`.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let d = section("model", data)?;
        let mut model_dirs = get(d, "model_dirs", Value::List(vec![]));
        let model_dir = get_null(d, "model_dir");
        if !model_dirs.truthy() && model_dir.truthy() {
            model_dirs = Value::List(vec![model_dir.clone()]);
        }
        Ok(Self {
            model_dirs,
            model_dir,
            model_fallback: get(d, "model_fallback", Value::Bool(false)),
            hide_helper_models: get(d, "hide_helper_models", Value::Bool(false)),
            single_model_mode: get(d, "single_model_mode", Value::Bool(false)),
        })
    }

    /// `ModelSettings.to_dict`.
    pub fn to_dict(&self) -> Result<Value, ConfigError> {
        let model_dir = if self.model_dirs.truthy() {
            match &self.model_dirs {
                Value::List(items) => items.first().cloned().unwrap_or(Value::Null),
                Value::Str(s) => Value::Str(s.chars().take(1).collect()),
                other => {
                    return Err(ConfigError::value(
                        "model.model_dirs",
                        format!("'{}' object is not subscriptable", other.type_name()),
                    ));
                }
            }
        } else {
            self.model_dir.clone()
        };
        Ok(dict([
            ("model_dirs", self.model_dirs.clone()),
            ("model_dir", model_dir),
            ("model_fallback", self.model_fallback.clone()),
            ("hide_helper_models", self.hide_helper_models.clone()),
            ("single_model_mode", self.single_model_mode.clone()),
        ]))
    }
}

/// `MemorySettings`.
#[derive(Debug, Clone, PartialEq)]
pub struct MemorySettings {
    pub prefill_memory_guard: Value,
    pub memory_guard_tier: String,
    pub memory_guard_custom_ceiling_gb: f64,
    pub soft_threshold: f64,
    pub hard_threshold: f64,
    pub prefill_safe_zone_ratio: f64,
    pub prefill_min_chunk_tokens: i128,
}

impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            prefill_memory_guard: Value::Bool(true),
            memory_guard_tier: "balanced".into(),
            memory_guard_custom_ceiling_gb: 0.0,
            soft_threshold: 0.85,
            hard_threshold: 0.95,
            prefill_safe_zone_ratio: 0.80,
            prefill_min_chunk_tokens: 32,
        }
    }
}

const MEMORY_GUARD_TIERS: [&str; 4] = ["safe", "balanced", "aggressive", "custom"];

impl MemorySettings {
    /// `MemorySettings.from_dict`.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let d = section("memory", data)?;
        let mut tier = get(d, "memory_guard_tier", str_value("balanced"))
            .py_str()
            .to_lowercase();
        if !MEMORY_GUARD_TIERS.contains(&tier.as_str()) {
            tier = "balanced".into();
        }
        let f =
            |key: &str, default: f64| float_of("memory", key, &get(d, key, Value::Float(default)));
        Ok(Self {
            prefill_memory_guard: get(d, "prefill_memory_guard", Value::Bool(true)),
            memory_guard_tier: tier,
            memory_guard_custom_ceiling_gb: f("memory_guard_custom_ceiling_gb", 0.0)?,
            soft_threshold: f("soft_threshold", 0.85)?,
            hard_threshold: f("hard_threshold", 0.95)?,
            prefill_safe_zone_ratio: f("prefill_safe_zone_ratio", 0.80)?,
            prefill_min_chunk_tokens: py_int(&get(d, "prefill_min_chunk_tokens", Value::Int(32)))
                .map_err(|m| {
                ConfigError::value("memory.prefill_min_chunk_tokens", m)
            })?,
        })
    }

    /// `MemorySettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        dict([
            ("prefill_memory_guard", self.prefill_memory_guard.clone()),
            (
                "memory_guard_tier",
                Value::Str(self.memory_guard_tier.clone()),
            ),
            (
                "memory_guard_custom_ceiling_gb",
                Value::Float(self.memory_guard_custom_ceiling_gb),
            ),
            ("soft_threshold", Value::Float(self.soft_threshold)),
            ("hard_threshold", Value::Float(self.hard_threshold)),
            (
                "prefill_safe_zone_ratio",
                Value::Float(self.prefill_safe_zone_ratio),
            ),
            (
                "prefill_min_chunk_tokens",
                Value::Int(self.prefill_min_chunk_tokens),
            ),
        ])
    }
}

/// `SchedulerSettings`.
#[derive(Debug, Clone, PartialEq)]
pub struct SchedulerSettings {
    pub max_concurrent_requests: Value,
    pub embedding_batch_size: Value,
    pub chunked_prefill: bool,
    pub prefill_priority: Value,
    pub concurrent_priority: Value,
}

impl Default for SchedulerSettings {
    fn default() -> Self {
        Self {
            max_concurrent_requests: Value::Int(8),
            embedding_batch_size: Value::Int(32),
            chunked_prefill: false,
            prefill_priority: str_value("context"),
            concurrent_priority: str_value("balanced"),
        }
    }
}

const CONCURRENT_PRIORITIES: [&str; 3] = ["prefill", "balanced", "decode"];

impl SchedulerSettings {
    /// `SchedulerSettings.from_dict`, including the legacy key migrations.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let d = section("scheduler", data)?;
        let present = |key: &str| d.get(key).filter(|v| **v != Value::Null).cloned();
        let max_concurrent_requests = present("max_concurrent_requests")
            .or_else(|| present("max_num_seqs"))
            .or_else(|| present("completion_batch_size"))
            .unwrap_or(Value::Int(8));
        let mut prefill_priority = get(d, "prefill_priority", str_value("context"));
        if !matches!(prefill_priority.as_str(), Some("context" | "speed")) {
            prefill_priority = str_value("context");
        }
        let mut concurrent_priority = get_null(d, "concurrent_priority");
        if !concurrent_priority
            .as_str()
            .is_some_and(|p| CONCURRENT_PRIORITIES.contains(&p))
        {
            let fairness = get(d, "decode_fairness", Value::Bool(true));
            concurrent_priority = str_value(if fairness.truthy() {
                "balanced"
            } else {
                "prefill"
            });
        }
        Ok(Self {
            max_concurrent_requests,
            embedding_batch_size: get(d, "embedding_batch_size", Value::Int(32)),
            chunked_prefill: get(d, "chunked_prefill", Value::Bool(false)).truthy(),
            prefill_priority,
            concurrent_priority,
        })
    }

    /// `SchedulerSettings.decode_fairness`.
    pub fn decode_fairness(&self) -> bool {
        self.concurrent_priority.as_str() != Some("prefill")
    }

    /// `SchedulerSettings.to_dict`, which adds the legacy `decode_fairness` key.
    pub fn to_dict(&self) -> Value {
        dict([
            (
                "max_concurrent_requests",
                self.max_concurrent_requests.clone(),
            ),
            ("embedding_batch_size", self.embedding_batch_size.clone()),
            ("chunked_prefill", Value::Bool(self.chunked_prefill)),
            ("prefill_priority", self.prefill_priority.clone()),
            ("concurrent_priority", self.concurrent_priority.clone()),
            ("decode_fairness", Value::Bool(self.decode_fairness())),
        ])
    }
}

/// `CacheSettings`. `gdn_ssd_split_enabled` holds `None`, `true`, `false`,
/// or the invalid value Python keeps for `validate()` to report.
#[derive(Debug, Clone, PartialEq)]
pub struct CacheSettings {
    pub enabled: Value,
    pub hot_cache_only: Value,
    pub ssd_cache_dir: Value,
    pub ssd_cache_max_size: Value,
    pub hot_cache_max_size: Value,
    pub hot_cache_write_through: bool,
    pub ane_compile_cache: bool,
    pub initial_cache_blocks: Value,
    pub gdn_ssd_split_enabled: Value,
    pub gdn_ssd_pending_max_size: Value,
    pub gdn_sidecar_state_dtype: String,
}

impl Default for CacheSettings {
    fn default() -> Self {
        Self {
            enabled: Value::Bool(true),
            hot_cache_only: Value::Bool(false),
            ssd_cache_dir: Value::Null,
            ssd_cache_max_size: str_value("auto"),
            hot_cache_max_size: str_value("0"),
            hot_cache_write_through: false,
            ane_compile_cache: false,
            initial_cache_blocks: Value::Int(256),
            gdn_ssd_split_enabled: Value::Null,
            gdn_ssd_pending_max_size: str_value("512MB"),
            gdn_sidecar_state_dtype: "fp32".into(),
        }
    }
}

fn storage_to_split(mode: &str) -> Value {
    match mode {
        "auto" => Value::Null,
        "ssd" | "ssd_sidecar" => Value::Bool(true),
        "hot" | "embedded" => Value::Bool(false),
        other => str_value(other),
    }
}

impl CacheSettings {
    /// `CacheSettings.from_dict`, including the GDN storage mode reconciliation.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let d = section("cache", data)?;
        let mut hot_cache_max_size = get(d, "hot_cache_max_size", str_value("0"));
        if hot_cache_max_size
            .as_str()
            .is_some_and(|s| s.to_lowercase() == "auto")
        {
            hot_cache_max_size = str_value("0");
        }
        let split = match d.get("gdn_snapshot_storage").filter(|v| **v != Value::Null) {
            None => get_null(d, "gdn_ssd_split_enabled"),
            Some(mode) => {
                let normalized = mode.py_str().trim().to_lowercase();
                let split = storage_to_split(&normalized);
                // Python compares with `is not`: only None, True and False are identical objects.
                let identical = |a: &Value, b: &Value| {
                    matches!((a, b), (Value::Null, Value::Null))
                        || matches!((a, b), (Value::Bool(x), Value::Bool(y)) if x == y)
                };
                match d.get("gdn_ssd_split_enabled") {
                    Some(legacy) if normalized != "auto" && !identical(legacy, &split) => {
                        str_value("conflict")
                    }
                    _ => split,
                }
            }
        };
        Ok(Self {
            enabled: get(d, "enabled", Value::Bool(true)),
            hot_cache_only: get(d, "hot_cache_only", Value::Bool(false)),
            gdn_ssd_split_enabled: split,
            gdn_ssd_pending_max_size: get(d, "gdn_ssd_pending_max_size", str_value("512MB")),
            gdn_sidecar_state_dtype: get(d, "gdn_sidecar_precision", str_value("fp32"))
                .py_str()
                .to_lowercase(),
            ssd_cache_dir: get_null(d, "ssd_cache_dir"),
            ssd_cache_max_size: get(d, "ssd_cache_max_size", str_value("auto")),
            hot_cache_max_size,
            hot_cache_write_through: get(d, "hot_cache_write_through", Value::Bool(false)).truthy(),
            ane_compile_cache: get(d, "ane_compile_cache", Value::Bool(false)).truthy(),
            initial_cache_blocks: get(d, "initial_cache_blocks", Value::Int(256)),
        })
    }

    /// `CacheSettings.get_gdn_snapshot_storage`.
    pub fn gdn_snapshot_storage(&self) -> Value {
        match &self.gdn_ssd_split_enabled {
            Value::Null => str_value("auto"),
            Value::Bool(true) => str_value("ssd_sidecar"),
            Value::Bool(false) => str_value("embedded"),
            other => Value::Str(other.py_str()),
        }
    }

    /// `CacheSettings.get_gdn_ssd_split_enabled`; Python's `and` returns
    /// `enabled` itself when it is falsy.
    pub fn gdn_ssd_split_effective(&self) -> Value {
        match &self.gdn_ssd_split_enabled {
            Value::Bool(b) => Value::Bool(*b),
            Value::Null if !self.enabled.truthy() => self.enabled.clone(),
            Value::Null => Value::Bool(!self.hot_cache_only.truthy()),
            _ => Value::Bool(false),
        }
    }

    /// `CacheSettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        dict([
            ("enabled", self.enabled.clone()),
            ("hot_cache_only", self.hot_cache_only.clone()),
            ("gdn_ssd_split_enabled", self.gdn_ssd_split_effective()),
            ("gdn_snapshot_storage", self.gdn_snapshot_storage()),
            (
                "gdn_ssd_pending_max_size",
                self.gdn_ssd_pending_max_size.clone(),
            ),
            (
                "gdn_sidecar_precision",
                Value::Str(self.gdn_sidecar_state_dtype.clone()),
            ),
            ("ssd_cache_dir", self.ssd_cache_dir.clone()),
            ("ssd_cache_max_size", self.ssd_cache_max_size.clone()),
            ("hot_cache_max_size", self.hot_cache_max_size.clone()),
            (
                "hot_cache_write_through",
                Value::Bool(self.hot_cache_write_through),
            ),
            ("ane_compile_cache", Value::Bool(self.ane_compile_cache)),
            ("initial_cache_blocks", self.initial_cache_blocks.clone()),
        ])
    }
}

/// A raw-valued section whose `from_dict` is `data.get(key, default)` for
/// every field and whose `to_dict` writes the fields in declaration order.
#[derive(Debug, Clone, PartialEq)]
pub struct RawSection {
    name: &'static str,
    fields: Map,
}

impl RawSection {
    fn defaults(name: &'static str, spec: &[(&str, Value)]) -> Self {
        Self {
            name,
            fields: spec
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        }
    }

    fn from_spec(
        name: &'static str,
        spec: &[(&str, Value)],
        data: &Value,
    ) -> Result<Self, ConfigError> {
        let d = section(name, data)?;
        Ok(Self {
            name,
            fields: spec
                .iter()
                .map(|(k, v)| (k.to_string(), get(d, k, v.clone())))
                .collect(),
        })
    }

    /// The value of `key`, `Value::Null` when the section has no such field.
    pub fn get(&self, key: &str) -> &Value {
        self.fields.get(key).unwrap_or(&Value::Null)
    }

    /// Section name as it appears in `settings.json`.
    pub fn name(&self) -> &'static str {
        self.name
    }

    fn set(&mut self, key: &str, value: Value) {
        self.fields.insert(key.to_string(), value);
    }

    /// The section as Python's `to_dict` returns it.
    pub fn to_dict(&self) -> Value {
        Value::Dict(self.fields.clone())
    }
}

macro_rules! raw_section {
    ($(#[$doc:meta])* $ty:ident, $name:literal, [$(($key:literal, $default:expr)),* $(,)?]) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq)]
        pub struct $ty(pub RawSection);

        impl $ty {
            fn spec() -> Vec<(&'static str, Value)> {
                vec![$(($key, $default)),*]
            }

            /// Python `from_dict`.
            pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
                RawSection::from_spec($name, &Self::spec(), data).map(Self)
            }

            /// Python `to_dict`.
            pub fn to_dict(&self) -> Value {
                self.0.to_dict()
            }
        }

        impl Default for $ty {
            fn default() -> Self {
                Self(RawSection::defaults($name, &Self::spec()))
            }
        }
    };
}

raw_section!(
    /// `MCPSettings`.
    McpSettings, "mcp", [("config_path", Value::Null), ("expose_tools", Value::Bool(true))]
);
raw_section!(
    /// `HuggingFaceSettings`.
    HuggingFaceSettings, "huggingface",
    [("endpoint", str_value("")), ("hf_cache_enabled", Value::Bool(true)), ("token", str_value(""))]
);
raw_section!(
    /// `ModelScopeSettings`.
    ModelScopeSettings, "modelscope", [("endpoint", str_value(""))]
);
raw_section!(
    /// `NetworkSettings`.
    NetworkSettings, "network",
    [("http_proxy", str_value("")), ("https_proxy", str_value("")), ("no_proxy", str_value("")), ("ca_bundle", str_value(""))]
);
raw_section!(
    /// `SamplingSettings`.
    SamplingSettings, "sampling",
    [
        ("max_context_window", Value::Int(32768)),
        ("max_context_window_policy", Value::Null),
        ("max_tokens", Value::Int(32768)),
        ("temperature", Value::Float(1.0)),
        ("top_p", Value::Float(0.95)),
        ("top_k", Value::Int(0)),
        ("repetition_penalty", Value::Float(1.0)),
    ]
);
raw_section!(
    /// `LoggingSettings`.
    LoggingSettings, "logging", [("log_dir", Value::Null), ("retention_days", Value::Int(7))]
);
raw_section!(
    /// `UsageSettings`.
    UsageSettings, "usage", [("usage_history", Value::Bool(true))]
);
raw_section!(
    /// `ClaudeCodeSettings`.
    ClaudeCodeSettings, "claude_code",
    [
        ("mode", str_value("cloud")),
        ("opus_model", Value::Null),
        ("sonnet_model", Value::Null),
        ("haiku_model", Value::Null),
        ("desktop_enabled", Value::Bool(false)),
    ]
);
raw_section!(
    /// `ModelIdleTimeoutSettings`.
    IdleTimeoutSettings, "idle_timeout", [("idle_timeout_seconds", Value::Null)]
);

/// `TLSSettings`; empty or falsy certificate paths become `""`.
#[derive(Debug, Clone, PartialEq)]
pub struct TlsSettings(pub RawSection);

impl TlsSettings {
    fn spec() -> Vec<(&'static str, Value)> {
        vec![
            ("enabled", Value::Bool(false)),
            ("port", Value::Int(8443)),
            ("cert_file", str_value("")),
            ("key_file", str_value("")),
        ]
    }

    /// `TLSSettings.from_dict`.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let mut raw = RawSection::from_spec("tls", &Self::spec(), data)?;
        for key in ["cert_file", "key_file"] {
            if !raw.get(key).truthy() {
                raw.set(key, str_value(""));
            }
        }
        Ok(Self(raw))
    }

    /// `TLSSettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        self.0.to_dict()
    }
}

impl Default for TlsSettings {
    fn default() -> Self {
        Self(RawSection::defaults("tls", &Self::spec()))
    }
}

/// `UISettings`; layout and theme are kept only when they are dicts.
#[derive(Debug, Clone, PartialEq)]
pub struct UiSettings(pub RawSection);

impl UiSettings {
    fn spec() -> Vec<(&'static str, Value)> {
        vec![
            ("language", str_value("en")),
            ("dashboard_layout", Value::Null),
            ("custom_theme", Value::Null),
        ]
    }

    /// `UISettings.from_dict`.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let mut raw = RawSection::from_spec("ui", &Self::spec(), data)?;
        for key in ["dashboard_layout", "custom_theme"] {
            if raw.get(key).as_dict().is_none() {
                raw.set(key, Value::Null);
            }
        }
        Ok(Self(raw))
    }

    /// `UISettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        self.0.to_dict()
    }
}

impl Default for UiSettings {
    fn default() -> Self {
        Self(RawSection::defaults("ui", &Self::spec()))
    }
}

/// `AuthSettings`; `sub_keys` holds the `SubKeyEntry` dicts in order.
#[derive(Debug, Clone, PartialEq)]
pub struct AuthSettings {
    pub api_key: Value,
    pub secret_key: Value,
    pub skip_api_key_verification: Value,
    pub allow_unauthenticated_inference: Value,
    pub sub_keys: Vec<Map>,
}

impl Default for AuthSettings {
    fn default() -> Self {
        Self {
            api_key: Value::Null,
            secret_key: Value::Null,
            skip_api_key_verification: Value::Bool(false),
            allow_unauthenticated_inference: Value::Bool(false),
            sub_keys: Vec::new(),
        }
    }
}

impl AuthSettings {
    /// `AuthSettings.from_dict` with `SubKeyEntry.from_dict` for each sub key.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let d = section("auth", data)?;
        let mut sub_keys = Vec::new();
        match get(d, "sub_keys", Value::List(vec![])) {
            Value::List(items) => {
                for item in &items {
                    let entry = section("auth.sub_keys", item)?;
                    let mut out = Map::new();
                    for key in ["key", "name", "created_at"] {
                        out.insert(key.to_string(), get(entry, key, str_value("")));
                    }
                    sub_keys.push(out);
                }
            }
            other => {
                return Err(ConfigError::value(
                    "auth.sub_keys",
                    format!("'{}' object is not iterable", other.type_name()),
                ));
            }
        }
        Ok(Self {
            api_key: get_null(d, "api_key"),
            secret_key: get_null(d, "secret_key"),
            skip_api_key_verification: get(d, "skip_api_key_verification", Value::Bool(false)),
            allow_unauthenticated_inference: get(
                d,
                "allow_unauthenticated_inference",
                Value::Bool(false),
            ),
            sub_keys,
        })
    }

    /// `AuthSettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        dict([
            ("api_key", self.api_key.clone()),
            ("secret_key", self.secret_key.clone()),
            (
                "skip_api_key_verification",
                self.skip_api_key_verification.clone(),
            ),
            (
                "allow_unauthenticated_inference",
                self.allow_unauthenticated_inference.clone(),
            ),
            (
                "sub_keys",
                Value::List(self.sub_keys.iter().cloned().map(Value::Dict).collect()),
            ),
        ])
    }
}

/// `IntegrationSettings`.
#[derive(Debug, Clone, PartialEq)]
pub struct IntegrationSettings(pub RawSection);

impl IntegrationSettings {
    fn spec() -> Vec<(&'static str, Value)> {
        vec![
            ("codex_model", Value::Null),
            ("opencode_model", Value::Null),
            ("openclaw_model", Value::Null),
            ("hermes_model", Value::Null),
            ("pi_model", Value::Null),
            ("vibe_model", Value::Null),
            ("copilot_model", Value::Null),
            ("dsh_model", Value::Null),
            ("openclaw_tools_profile", str_value("coding")),
            ("markitdown_enabled", Value::Bool(true)),
            ("markitdown_expose_model", Value::Bool(false)),
            ("markitdown_max_file_size_mb", Value::Int(25)),
            ("markitdown_max_files_per_request", Value::Int(5)),
            ("markitdown_pdf_processing_engine", str_value("markitdown")),
            ("macos_say_enabled", Value::Bool(false)),
            ("web_search_provider", str_value("ddgs")),
            ("web_search_brave_api_key", str_value("")),
            ("web_search_searxng_url", str_value("")),
            ("web_search_ddgs_backends", str_value("")),
            ("web_search_max_results", Value::Int(3)),
            ("web_search_content_mode", str_value("snippet")),
            ("web_search_content_truncate", Value::Bool(true)),
            ("web_search_content_max_chars", Value::Int(20000)),
            ("splash_path", Value::Null),
            ("splash_kv_format", str_value("int8")),
            ("splash_activations", str_value("bf16")),
            ("splash_max_memory_gb", Value::Null),
            ("splash_ssd_cache_gb", Value::Null),
            ("splash_sparse_kv_memory_gb", Value::Null),
            ("splash_ane_prefill", Value::Bool(true)),
            ("splash_max_concurrent_requests", Value::Null),
            ("splash_strict_thinking", Value::Bool(false)),
            ("transformers_engine_enabled", Value::Bool(false)),
            ("latest_transformers_enabled", Value::Bool(false)),
        ]
    }

    /// `IntegrationSettings.from_dict`.
    pub fn from_dict(data: &Value) -> Result<Self, ConfigError> {
        let mut raw = RawSection::from_spec("integrations", &Self::spec(), data)?;
        let say = raw.get("macos_say_enabled").truthy();
        raw.set("macos_say_enabled", Value::Bool(say));
        if !raw.get("splash_path").truthy() {
            raw.set("splash_path", Value::Null);
        }
        Ok(Self(raw))
    }

    /// `IntegrationSettings.to_dict`.
    pub fn to_dict(&self) -> Value {
        self.0.to_dict()
    }
}

impl Default for IntegrationSettings {
    fn default() -> Self {
        Self(RawSection::defaults("integrations", &Self::spec()))
    }
}

/// Section names in the order `GlobalSettings.save` writes them.
pub const SECTION_NAMES: [&str; 18] = [
    "server",
    "model",
    "memory",
    "scheduler",
    "cache",
    "auth",
    "mcp",
    "huggingface",
    "modelscope",
    "network",
    "tls",
    "sampling",
    "logging",
    "claude_code",
    "integrations",
    "ui",
    "usage",
    "idle_timeout",
];

/// `<Section>.from_dict(data).to_dict()` for the section called `name`.
pub fn section_round_trip(name: &str, data: &Value) -> Result<Value, ConfigError> {
    Ok(match name {
        "server" => ServerSettings::from_dict(data)?.to_dict(),
        "model" => ModelSection::from_dict(data)?.to_dict()?,
        "memory" => MemorySettings::from_dict(data)?.to_dict(),
        "scheduler" => SchedulerSettings::from_dict(data)?.to_dict(),
        "cache" => CacheSettings::from_dict(data)?.to_dict(),
        "auth" => AuthSettings::from_dict(data)?.to_dict(),
        "mcp" => McpSettings::from_dict(data)?.to_dict(),
        "huggingface" => HuggingFaceSettings::from_dict(data)?.to_dict(),
        "modelscope" => ModelScopeSettings::from_dict(data)?.to_dict(),
        "network" => NetworkSettings::from_dict(data)?.to_dict(),
        "tls" => TlsSettings::from_dict(data)?.to_dict(),
        "sampling" => SamplingSettings::from_dict(data)?.to_dict(),
        "logging" => LoggingSettings::from_dict(data)?.to_dict(),
        "claude_code" => ClaudeCodeSettings::from_dict(data)?.to_dict(),
        "integrations" => IntegrationSettings::from_dict(data)?.to_dict(),
        "ui" => UiSettings::from_dict(data)?.to_dict(),
        "usage" => UsageSettings::from_dict(data)?.to_dict(),
        "idle_timeout" => IdleTimeoutSettings::from_dict(data)?.to_dict(),
        other => {
            return Err(ConfigError::value(
                "settings",
                format!("unknown section {other:?}"),
            ));
        }
    })
}
