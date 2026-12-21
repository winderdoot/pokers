//! Runtime `.env` file reader for API keys (never committed to git).

use std::fs;
use std::path::Path;

pub const DEFAULT_ENV_FILE_PATH: &str = ".env";
pub const DEFAULT_API_KEY_NAME: &str = "OPENROUTER_API_KEY";

/// User-configurable `.env` file path and variable name for loading LLM API keys at runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvKeyConfig {
    pub env_file_path: String,
    pub key_name: String,
}

impl Default for EnvKeyConfig {
    fn default() -> Self {
        Self {
            env_file_path: DEFAULT_ENV_FILE_PATH.to_string(),
            key_name: DEFAULT_API_KEY_NAME.to_string(),
        }
    }
}

/// Resolution result for an API key lookup, safe to display in the UI (never includes the secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiKeyStatus {
    LoadedFromFile,
    LoadedFromEnv,
    FileNotFound,
    KeyMissing,
}

impl ApiKeyStatus {
    pub fn is_available(&self) -> bool {
        matches!(self, Self::LoadedFromFile | Self::LoadedFromEnv)
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::LoadedFromFile => "Key loaded from .env file",
            Self::LoadedFromEnv => "Key loaded from environment",
            Self::FileNotFound => ".env file not found (fallback active)",
            Self::KeyMissing => "Key not found in .env or environment",
        }
    }
}

/// Resolves the API key according to `config`:
/// 1. Reads `config.env_file_path` (if it exists) and looks up `config.key_name`.
/// 2. Falls back to `std::env::var(&config.key_name)`.
pub fn resolve_api_key(config: &EnvKeyConfig) -> (Option<String>, ApiKeyStatus) {
    let key_name = config.key_name.trim();
    if key_name.is_empty() {
        return (None, ApiKeyStatus::KeyMissing);
    }

    let path_str = config.env_file_path.trim();
    let file_exists = !path_str.is_empty() && Path::new(path_str).exists();

    if file_exists
        && let Ok(contents) = fs::read_to_string(path_str)
        && let Some(val) = parse_env_value(&contents, key_name)
    {
        return (Some(val), ApiKeyStatus::LoadedFromFile);
    }

    if let Ok(env_val) = std::env::var(key_name) {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            return (Some(trimmed.to_string()), ApiKeyStatus::LoadedFromEnv);
        }
    }

    if !file_exists {
        (None, ApiKeyStatus::FileNotFound)
    } else {
        (None, ApiKeyStatus::KeyMissing)
    }
}

/// Parses a standard `.env` file body and returns the trimmed value for `target_key`.
///
/// Supports optional `export ` prefix, `#` comments, blank lines, and single/double-quoted values.
pub fn parse_env_value(contents: &str, target_key: &str) -> Option<String> {
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map_or(line, str::trim_start);
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        if k.trim() != target_key {
            continue;
        }
        let v = v.trim();
        let unquoted = if (v.starts_with('"') && v.ends_with('"') && v.len() >= 2)
            || (v.starts_with('\'') && v.ends_with('\'') && v.len() >= 2)
        {
            &v[1..v.len() - 1]
        } else {
            // Strip inline `# comment` on unquoted values.
            v.split('#').next().unwrap_or(v).trim()
        };
        if !unquoted.is_empty() {
            return Some(unquoted.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_and_quoted_env_entries() {
        let body = r#"
            # Comment line
            OTHER_KEY=123
            export OPENROUTER_API_KEY="sk-or-v1-secret-123"
            SINGLE='hello-world'
            INLINE=abc123 # trailing comment
        "#;
        assert_eq!(
            parse_env_value(body, "OPENROUTER_API_KEY").as_deref(),
            Some("sk-or-v1-secret-123")
        );
        assert_eq!(parse_env_value(body, "SINGLE").as_deref(), Some("hello-world"));
        assert_eq!(parse_env_value(body, "INLINE").as_deref(), Some("abc123"));
        assert_eq!(parse_env_value(body, "MISSING"), None);
    }
}
