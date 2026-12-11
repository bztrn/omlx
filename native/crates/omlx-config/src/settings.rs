// SPDX-License-Identifier: Apache-2.0
//! `GlobalSettings`: the whole of `settings.json`.

use std::path::Path;

use crate::error::ConfigError;
use crate::pyjson::{self, Map, Value};
use crate::sections::{
    AuthSettings, CacheSettings, ClaudeCodeSettings, HuggingFaceSettings, IdleTimeoutSettings,
    IntegrationSettings, LoggingSettings, McpSettings, MemorySettings, ModelScopeSettings,
    ModelSection, NetworkSettings, SamplingSettings, SchedulerSettings, ServerSettings,
    TlsSettings, UiSettings, UsageSettings,
};

/// The version string `GlobalSettings.save` writes.
pub const SETTINGS_VERSION: &str = "1.0";

/// All sections of `settings.json`, as `GlobalSettings` holds them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Settings {
    pub server: ServerSettings,
    pub model: ModelSection,
    pub memory: MemorySettings,
    pub scheduler: SchedulerSettings,
    pub cache: CacheSettings,
    pub auth: AuthSettings,
    pub mcp: McpSettings,
    pub huggingface: HuggingFaceSettings,
    pub modelscope: ModelScopeSettings,
    pub network: NetworkSettings,
    pub tls: TlsSettings,
    pub sampling: SamplingSettings,
    pub logging: LoggingSettings,
    pub claude_code: ClaudeCodeSettings,
    pub integrations: IntegrationSettings,
    pub ui: UiSettings,
    pub usage: UsageSettings,
    pub idle_timeout: IdleTimeoutSettings,
}

/// What `load_text` found.
#[derive(Debug, Clone, PartialEq)]
pub enum Loaded {
    /// The text parsed and every present section was applied.
    Parsed(Settings),
    /// The text is not JSON; Python logs, quarantines the file and uses defaults.
    Corrupt(Settings),
}

impl Settings {
    /// Applies the sections present in a parsed document over the defaults,
    /// as `GlobalSettings._load_from_file` does.
    pub fn from_value(data: &Value) -> Result<Self, ConfigError> {
        let root = data.as_dict().ok_or_else(|| {
            ConfigError::value(
                "settings",
                format!("'{}' object has no attribute 'get'", data.type_name()),
            )
        })?;
        let mut s = Settings::default();
        let has = |key: &str| root.get(key);
        if let Some(v) = has("server") {
            s.server = ServerSettings::from_dict(v)?;
        }
        if let Some(v) = has("model") {
            s.model = ModelSection::from_dict(v)?;
        }
        if let Some(v) = has("memory") {
            s.memory = MemorySettings::from_dict(v)?;
        }
        if let Some(v) = has("scheduler") {
            s.scheduler = SchedulerSettings::from_dict(v)?;
        }
        if let Some(v) = has("cache") {
            s.cache = CacheSettings::from_dict(v)?;
        }
        if let Some(v) = has("auth") {
            s.auth = AuthSettings::from_dict(v)?;
        }
        if let Some(v) = has("mcp") {
            s.mcp = McpSettings::from_dict(v)?;
        }
        if let Some(v) = has("huggingface") {
            s.huggingface = HuggingFaceSettings::from_dict(v)?;
        }
        if let Some(v) = has("modelscope") {
            s.modelscope = ModelScopeSettings::from_dict(v)?;
        }
        if let Some(v) = has("network") {
            s.network = NetworkSettings::from_dict(v)?;
        }
        if let Some(v) = has("tls") {
            s.tls = TlsSettings::from_dict(v)?;
        }
        if let Some(v) = has("sampling") {
            s.sampling = SamplingSettings::from_dict(v)?;
        }
        if let Some(v) = has("logging") {
            s.logging = LoggingSettings::from_dict(v)?;
        }
        if let Some(v) = has("claude_code") {
            s.claude_code = ClaudeCodeSettings::from_dict(v)?;
        }
        if let Some(v) = has("integrations") {
            s.integrations = IntegrationSettings::from_dict(v)?;
        }
        if let Some(v) = has("ui") {
            s.ui = UiSettings::from_dict(v)?;
        }
        if let Some(v) = has("usage") {
            s.usage = UsageSettings::from_dict(v)?;
        }
        if let Some(v) = has("idle_timeout") {
            s.idle_timeout = IdleTimeoutSettings::from_dict(v)?;
        }
        Ok(s)
    }

    /// Loads the text of a `settings.json`. Text Python also rejects yields
    /// `Loaded::Corrupt` with defaults; text Python accepts but the parser cannot
    /// represent is `ConfigError::Unsupported`; a section Python cannot convert yields an error.
    pub fn load_text(text: &str) -> Result<Loaded, ConfigError> {
        match pyjson::parse(text) {
            Ok(value) => Settings::from_value(&value).map(Loaded::Parsed),
            Err(ConfigError::Json { .. }) => Ok(Loaded::Corrupt(Settings::default())),
            Err(other) => Err(other),
        }
    }

    /// The document `GlobalSettings.save` writes, before `ensure_directories`.
    pub fn to_value(&self) -> Result<Value, ConfigError> {
        let mut root = Map::new();
        root.insert("version".into(), Value::Str(SETTINGS_VERSION.into()));
        root.insert("server".into(), self.server.to_dict());
        root.insert("model".into(), self.model.to_dict()?);
        root.insert("memory".into(), self.memory.to_dict());
        root.insert("scheduler".into(), self.scheduler.to_dict());
        root.insert("cache".into(), self.cache.to_dict());
        root.insert("auth".into(), self.auth.to_dict());
        root.insert("mcp".into(), self.mcp.to_dict());
        root.insert("huggingface".into(), self.huggingface.to_dict());
        root.insert("modelscope".into(), self.modelscope.to_dict());
        root.insert("network".into(), self.network.to_dict());
        root.insert("tls".into(), self.tls.to_dict());
        root.insert("sampling".into(), self.sampling.to_dict());
        root.insert("logging".into(), self.logging.to_dict());
        root.insert("claude_code".into(), self.claude_code.to_dict());
        root.insert("integrations".into(), self.integrations.to_dict());
        root.insert("ui".into(), self.ui.to_dict());
        root.insert("usage".into(), self.usage.to_dict());
        root.insert("idle_timeout".into(), self.idle_timeout.to_dict());
        Ok(Value::Dict(root))
    }

    /// `json.dumps(data, indent=2)` of `to_value`.
    pub fn to_json_string(&self) -> Result<String, ConfigError> {
        self.to_value().map(|v| pyjson::dumps_indent2(&v))
    }
}

/// Reads `path` as `GlobalSettings._load_from_file` does.
pub fn read_text(path: &Path) -> Result<String, ConfigError> {
    std::fs::read_to_string(path).map_err(|e| ConfigError::io(path, e))
}
