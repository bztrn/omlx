// SPDX-License-Identifier: Apache-2.0
//! `GlobalSettings.validate`, message for message.

use std::path::Path;

use crate::error::ConfigError;
use crate::net::{is_loopback_bind, is_valid_bind_host};
use crate::pyconv::parse_size;
use crate::pyjson::{Value, float_repr};
use crate::settings::Settings;

/// Checks that a TLS certificate chain and key can be loaded; returns the
/// message `tls_config_error` produces when they cannot.
pub trait TlsPairCheck {
    /// `None` when the pair loads.
    fn check(&self, cert_file: &str, key_file: &str) -> Option<String>;
}

/// Reports files that cannot be opened with Python's `[Errno N] text` form.
/// It does not parse the PEM data or match the key to the certificate.
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenFilesCheck;

fn expand_user(path: &str) -> String {
    match (path.strip_prefix('~'), std::env::var("HOME")) {
        (Some(rest), Ok(home)) if rest.is_empty() || rest.starts_with('/') => {
            format!("{home}{rest}")
        }
        _ => path.to_string(),
    }
}

impl TlsPairCheck for OpenFilesCheck {
    fn check(&self, cert_file: &str, key_file: &str) -> Option<String> {
        for file in [cert_file, key_file] {
            if let Err(err) = std::fs::File::open(Path::new(&expand_user(file))) {
                let code = err.raw_os_error().unwrap_or(0);
                let text = err.to_string();
                let text = text.split(" (os error").next().unwrap_or(&text).to_string();
                return Some(format!(
                    "TLS certificate chain and private key cannot be loaded: [Errno {code}] {text}"
                ));
            }
        }
        None
    }
}

fn type_error(context: &str, a: &Value) -> ConfigError {
    ConfigError::value(
        context,
        format!("comparison not supported for '{}'", a.type_name()),
    )
}

fn number(context: &str, v: &Value) -> Result<f64, ConfigError> {
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Int(i) => Ok(*i as f64),
        Value::Float(f) => Ok(*f),
        other => Err(type_error(context, other)),
    }
}

fn lt(context: &str, v: &Value, bound: f64) -> Result<bool, ConfigError> {
    Ok(number(context, v)? < bound)
}

fn le(context: &str, v: &Value, bound: f64) -> Result<bool, ConfigError> {
    Ok(number(context, v)? <= bound)
}

fn in_range(context: &str, v: &Value, low: f64, high: f64) -> Result<bool, ConfigError> {
    let n = number(context, v)?;
    Ok(low <= n && n <= high)
}

fn str_of<'a>(context: &str, v: &'a Value) -> Result<&'a str, ConfigError> {
    v.as_str().ok_or_else(|| {
        ConfigError::value(
            context,
            format!("'{}' object has no attribute 'lower'", v.type_name()),
        )
    })
}

fn require_http(
    errors: &mut Vec<String>,
    label: &str,
    value: &Value,
    quote: bool,
) -> Result<(), ConfigError> {
    if !value.truthy() {
        return Ok(());
    }
    let text = str_of(label, value)?.trim();
    if !text.is_empty() && !(text.starts_with("http://") || text.starts_with("https://")) {
        if quote {
            errors.push(format!(
                "Invalid {label}: '{text}' (must start with http:// or https://)"
            ));
        } else {
            errors.push(format!(
                "Invalid {label}: {text} (must start with http:// or https://)"
            ));
        }
    }
    Ok(())
}

fn size_check(errors: &mut Vec<String>, name: &str, value: &Value, positive: bool) {
    match parse_size(value) {
        Ok(size) if positive && size <= 0 => errors.push(format!("{name} must be positive")),
        Ok(_) => {}
        Err(message) => errors.push(format!("Invalid {name}: {message}")),
    }
}

impl Settings {
    /// `GlobalSettings.validate` with the default TLS check.
    pub fn validate(&self) -> Result<Vec<String>, ConfigError> {
        self.validate_with(&OpenFilesCheck)
    }

    /// `GlobalSettings.validate`. An `Err` stands for an exception Python raises
    /// from `validate()` itself (a comparison between incompatible types).
    pub fn validate_with(&self, tls: &dyn TlsPairCheck) -> Result<Vec<String>, ConfigError> {
        let mut errors = Vec::new();
        let server = &self.server;
        let auth = &self.auth;
        let tls_section = &self.tls.0;

        if !matches!(auth.allow_unauthenticated_inference, Value::Bool(_)) {
            errors.push("auth.allow_unauthenticated_inference must be a boolean".into());
        }

        let tls_port = tls_section.get("port");
        if !in_range("server.port", &server.port, 1.0, 65535.0)? {
            errors.push(format!(
                "Invalid port: {} (must be 1-65535)",
                server.port.py_str()
            ));
        }
        if !in_range("tls.port", tls_port, 1.0, 65535.0)? {
            errors.push(format!(
                "Invalid TLS port: {} (must be 1-65535)",
                tls_port.py_str()
            ));
        } else if tls_section.get("enabled").truthy()
            && number("tls.port", tls_port)? == number("server.port", &server.port)?
        {
            errors.push("TLS port must differ from the local HTTP port".into());
        }

        let host_parts: Vec<&str> = server
            .host
            .split(',')
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .collect();
        let mut hosts_valid = !host_parts.is_empty();
        if host_parts.is_empty() {
            errors.push("Server host cannot be empty".into());
        } else {
            for host in &host_parts {
                if !is_valid_bind_host(host) {
                    hosts_valid = false;
                    errors.push(format!(
                        "Invalid host: {} (must be a hostname or IP address)",
                        Value::Str((*host).to_string()).py_repr()
                    ));
                }
            }
        }
        if hosts_valid && !is_loopback_bind(&server.host) {
            if auth.skip_api_key_verification.truthy() {
                errors.push(format!(
                    "API key verification cannot be skipped when binding to a non-loopback host ({}).",
                    server.host
                ));
            } else if !auth.api_key.as_str().is_some_and(|k| !k.trim().is_empty()) {
                errors.push(format!(
                    "An API key is required when binding to a non-loopback host ({}). Set --api-key or OMLX_API_KEY, or bind to 127.0.0.1.",
                    server.host
                ));
            }
        }

        let log_level = str_of("server.log_level", &server.log_level)?;
        if !["trace", "debug", "info", "warning", "error", "critical"]
            .contains(&log_level.to_lowercase().as_str())
        {
            errors.push(format!(
                "Invalid log_level: {log_level} (must be one of {{'critical', 'debug', 'error', 'info', 'trace', 'warning'}})"
            ));
        }
        if !matches!(
            server.sse_keepalive_mode.as_str(),
            Some("chunk" | "comment" | "off")
        ) {
            errors.push(format!(
                "Invalid sse_keepalive_mode: {} (must be one of {{'chunk', 'comment', 'off'}})",
                server.sse_keepalive_mode.py_str()
            ));
        }
        if !matches!(server.front_door.as_str(), Some("python" | "native")) {
            errors.push(format!(
                "Invalid front_door: {} (must be one of ['python', 'native'])",
                server.front_door.py_str()
            ));
        }

        size_check(
            &mut errors,
            "max_audio_upload_size",
            &server.max_audio_upload_size,
            true,
        );
        size_check(
            &mut errors,
            "max_image_upload_size",
            &server.max_image_upload_size,
            true,
        );
        size_check(
            &mut errors,
            "max_request_body_size",
            &server.max_request_body_size,
            true,
        );
        if lt(
            "server.max_image_side_length",
            &server.max_image_side_length,
            0.0,
        )? {
            errors.push("max_image_side_length must be non-negative".into());
        }

        let tls_enabled = tls_section.get("enabled");
        if !matches!(tls_enabled, Value::Bool(_)) {
            errors.push("tls.enabled must be a boolean".into());
        } else if tls_enabled.truthy() {
            let cert = tls_section.get("cert_file");
            let key = tls_section.get("key_file");
            if !cert.truthy() || !key.truthy() {
                errors.push("TLS requires both a certificate chain and a private key.".into());
            } else if let Some(message) = tls.check(&cert.py_str(), &key.py_str()) {
                errors.push(message);
            }
        }
        if tls_enabled.truthy() && server.distributed_inference_enabled.truthy() {
            errors.push("TLS cannot be enabled together with distributed inference".into());
        }
        if !server.gpu_keep_warm_interval.is_finite() {
            errors.push("gpu_keep_warm_interval must be finite".into());
        }
        if !server.gpu_keep_warm_idle_window.is_finite() {
            errors.push("gpu_keep_warm_idle_window must be finite".into());
        }

        let memory = &self.memory;
        if !["aggressive", "balanced", "custom", "safe"]
            .contains(&memory.memory_guard_tier.as_str())
        {
            errors.push(format!(
                "Invalid memory_guard_tier: {} (must be one of ['aggressive', 'balanced', 'custom', 'safe'])",
                memory.memory_guard_tier
            ));
        }
        if memory.memory_guard_tier == "custom" && memory.memory_guard_custom_ceiling_gb <= 0.0 {
            errors.push(
                "memory_guard_custom_ceiling_gb must be > 0 when memory_guard_tier is 'custom'"
                    .into(),
            );
        }
        if !(0.5..=0.99).contains(&memory.prefill_safe_zone_ratio) {
            errors.push(format!(
                "prefill_safe_zone_ratio must be in [0.5, 0.99], got {}",
                float_repr(memory.prefill_safe_zone_ratio)
            ));
        }
        if !(1..=1024).contains(&memory.prefill_min_chunk_tokens) {
            errors.push(format!(
                "prefill_min_chunk_tokens must be in [1, 1024], got {}",
                memory.prefill_min_chunk_tokens
            ));
        }

        let scheduler = &self.scheduler;
        if le(
            "scheduler.max_concurrent_requests",
            &scheduler.max_concurrent_requests,
            0.0,
        )? {
            errors.push(format!(
                "Invalid max_concurrent_requests: {} (must be > 0)",
                scheduler.max_concurrent_requests.py_str()
            ));
        }
        if le(
            "scheduler.embedding_batch_size",
            &scheduler.embedding_batch_size,
            0.0,
        )? {
            errors.push(format!(
                "Invalid embedding_batch_size: {} (must be > 0)",
                scheduler.embedding_batch_size.py_str()
            ));
        }

        let cache = &self.cache;
        if cache.gdn_ssd_split_enabled == Value::Bool(true) && cache.hot_cache_only.truthy() {
            errors.push("gdn_ssd_split_enabled cannot be used with hot_cache_only".into());
        }
        size_check(
            &mut errors,
            "gdn_ssd_pending_max_size",
            &cache.gdn_ssd_pending_max_size,
            true,
        );
        if !["fp32", "bf16", "int8", "rht_int8", "rht_int16"]
            .contains(&cache.gdn_sidecar_state_dtype.as_str())
        {
            errors.push(
                "gdn_sidecar_state_dtype must be one of: fp32, bf16, int8, rht_int8, rht_int16"
                    .into(),
            );
        }
        if !matches!(cache.gdn_ssd_split_enabled, Value::Null | Value::Bool(_)) {
            errors.push("gdn_snapshot_storage must be one of: auto, ssd_sidecar, embedded".into());
        }
        let ssd_max = str_of("cache.ssd_cache_max_size", &cache.ssd_cache_max_size)?;
        if ssd_max.to_lowercase() != "auto" {
            size_check(
                &mut errors,
                "ssd_cache_max_size",
                &cache.ssd_cache_max_size,
                true,
            );
        }
        match parse_size(&cache.hot_cache_max_size) {
            Ok(size) if size < 0 => errors.push("hot_cache_max_size must be non-negative".into()),
            Ok(_) => {}
            Err(_)
                if str_of("cache.hot_cache_max_size", &cache.hot_cache_max_size)?
                    .trim()
                    .to_lowercase()
                    == "auto" =>
            {
                errors.push(
                    "Invalid hot_cache_max_size: 'auto' is not supported; use '0' to disable or a size like '8GB'".into(),
                );
            }
            Err(message) => errors.push(format!("Invalid hot_cache_max_size: {message}")),
        }
        if le(
            "cache.initial_cache_blocks",
            &cache.initial_cache_blocks,
            0.0,
        )? {
            errors.push(format!(
                "Invalid initial_cache_blocks: {} (must be > 0)",
                cache.initial_cache_blocks.py_str()
            ));
        }

        let sampling = &self.sampling.0;
        let policy = sampling.get("max_context_window_policy");
        if *policy != Value::Null && le("sampling.max_context_window_policy", policy, 0.0)? {
            errors.push(format!(
                "Invalid sampling max_context_window_policy: {} (must be > 0)",
                policy.py_str()
            ));
        }
        let max_tokens = sampling.get("max_tokens");
        if le("sampling.max_tokens", max_tokens, 0.0)? {
            errors.push(format!(
                "Invalid sampling max_tokens: {} (must be > 0)",
                max_tokens.py_str()
            ));
        }
        let temperature = sampling.get("temperature");
        if !in_range("sampling.temperature", temperature, 0.0, 2.0)? {
            errors.push(format!(
                "Invalid sampling temperature: {} (must be 0.0-2.0)",
                temperature.py_str()
            ));
        }
        let top_p = sampling.get("top_p");
        if !in_range("sampling.top_p", top_p, 0.0, 1.0)? {
            errors.push(format!(
                "Invalid sampling top_p: {} (must be 0.0-1.0)",
                top_p.py_str()
            ));
        }
        let top_k = sampling.get("top_k");
        if lt("sampling.top_k", top_k, 0.0)? {
            errors.push(format!(
                "Invalid sampling top_k: {} (must be >= 0)",
                top_k.py_str()
            ));
        }

        let mode = self.claude_code.0.get("mode");
        if !matches!(mode.as_str(), Some("local" | "cloud")) {
            errors.push(format!(
                "Invalid claude_code mode: '{}' (must be one of ['cloud', 'local'])",
                mode.py_str()
            ));
        }

        let integrations = &self.integrations.0;
        if le(
            "integrations.markitdown_max_file_size_mb",
            integrations.get("markitdown_max_file_size_mb"),
            0.0,
        )? {
            errors.push("markitdown_max_file_size_mb must be > 0".into());
        }
        if le(
            "integrations.markitdown_max_files_per_request",
            integrations.get("markitdown_max_files_per_request"),
            0.0,
        )? {
            errors.push("markitdown_max_files_per_request must be > 0".into());
        }
        let engine = integrations.get("markitdown_pdf_processing_engine");
        let engine_text = if engine.truthy() {
            engine.py_str()
        } else {
            String::new()
        };
        if engine_text.trim().is_empty() {
            errors.push("markitdown_pdf_processing_engine must not be empty".into());
        }
        if !matches!(
            integrations.get("splash_kv_format").as_str(),
            Some("bf16" | "int8" | "nvfp4")
        ) {
            errors.push("splash_kv_format must be one of ['bf16', 'int8', 'nvfp4']".into());
        }
        if !matches!(
            integrations.get("splash_activations").as_str(),
            Some("auto" | "bf16")
        ) {
            errors.push("splash_activations must be one of ['auto', 'bf16']".into());
        }
        let optional = |key: &str| Some(integrations.get(key)).filter(|v| **v != Value::Null);
        if let Some(v) = optional("splash_max_memory_gb")
            && le("integrations.splash_max_memory_gb", v, 0.0)?
        {
            errors.push("splash_max_memory_gb must be > 0".into());
        }
        if let Some(v) = optional("splash_ssd_cache_gb")
            && lt("integrations.splash_ssd_cache_gb", v, 0.0)?
        {
            errors.push("splash_ssd_cache_gb must be >= 0".into());
        }
        if let Some(v) = optional("splash_sparse_kv_memory_gb")
            && le("integrations.splash_sparse_kv_memory_gb", v, 0.0)?
        {
            errors.push("splash_sparse_kv_memory_gb must be > 0".into());
        }
        if let Some(v) = optional("splash_max_concurrent_requests")
            && !in_range("integrations.splash_max_concurrent_requests", v, 1.0, 8.0)?
        {
            errors.push("splash_max_concurrent_requests must be between 1 and 8".into());
        }

        require_http(
            &mut errors,
            "huggingface endpoint",
            self.huggingface.0.get("endpoint"),
            true,
        )?;
        require_http(
            &mut errors,
            "modelscope endpoint",
            self.modelscope.0.get("endpoint"),
            true,
        )?;
        require_http(
            &mut errors,
            "http_proxy",
            self.network.0.get("http_proxy"),
            true,
        )?;
        require_http(
            &mut errors,
            "https_proxy",
            self.network.0.get("https_proxy"),
            true,
        )?;
        Ok(errors)
    }
}
