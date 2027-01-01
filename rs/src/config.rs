//! Agent configuration, read from the same JSON files as the Python CLI
//! (`py/frontend/cli/config.json`). Keys the Rust version doesn't use yet, such as
//! `tools_dirs` and `a2a_servers`, are ignored.

use std::env;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub default_model_id: String,
    #[serde(default)]
    pub memory_dir: Option<String>,
    #[serde(default)]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub provider_config: Map<String, Value>,
    #[serde(default)]
    pub enabled_tools: Option<Vec<String>>,
    #[serde(default)]
    pub disabled_tools: Option<Vec<String>>,
}

/// Settings for the OpenAI-compatible provider (`provider_config.openai`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenAIConfig {
    pub api_key: String,
    pub base_url: Option<String>,
}

impl Config {
    pub fn from_file(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("cannot read config {}", path.display()))?;
        Self::from_json_str(&raw).with_context(|| format!("invalid config {}", path.display()))
    }

    /// Parse JSON config, allowing whole-line `//` comments and expanding `${VAR}` / `$VAR`
    /// environment references in strings (unset variables expand to "", as in Python).
    pub fn from_json_str(raw: &str) -> Result<Self> {
        let without_comments: String = raw
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut value: Value = serde_json::from_str(&without_comments)?;
        interpolate_env(&mut value);
        let config: Config = serde_json::from_value(value)?;
        if config.enabled_tools.is_some() && config.disabled_tools.is_some() {
            bail!("you can only have one of enabled_tools or disabled_tools");
        }
        if config.default_model_id.trim().is_empty() {
            bail!("default_model_id must be set");
        }
        Ok(config)
    }

    pub fn openai(&self) -> Result<OpenAIConfig> {
        let section = self
            .provider_config
            .get("openai")
            .cloned()
            .unwrap_or_default();
        let get = |key: &str| {
            section
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let Some(api_key) = get("api_key") else {
            bail!("provider_config.openai.api_key is empty; set it or the variable it references");
        };
        Ok(OpenAIConfig {
            api_key,
            base_url: get("base_url"),
        })
    }

    pub fn tool_enabled(&self, name: &str) -> bool {
        match (&self.enabled_tools, &self.disabled_tools) {
            (Some(enabled), _) => enabled.iter().any(|t| t == name),
            (None, Some(disabled)) => !disabled.iter().any(|t| t == name),
            (None, None) => true,
        }
    }
}

fn interpolate_env(value: &mut Value) {
    match value {
        Value::String(s) => *s = expand_env(s),
        Value::Array(items) => items.iter_mut().for_each(interpolate_env),
        Value::Object(map) => map.values_mut().for_each(interpolate_env),
        _ => {}
    }
}

pub fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'{') {
            chars.next();
            let name: String = chars.by_ref().take_while(|&c| c != '}').collect();
            out.push_str(&env::var(&name).unwrap_or_default());
        } else if chars
            .peek()
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == '_')
        {
            let mut name = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_ascii_alphanumeric() || c == '_' {
                    name.push(c);
                    chars.next();
                } else {
                    break;
                }
            }
            out.push_str(&env::var(&name).unwrap_or_default());
        } else {
            out.push('$');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_python_cli_config() {
        let home = env::var("HOME").unwrap();
        let raw = r#"{
  "default_model_id": "auto/coding:free",
  "tools_dirs": ["${HOME}/git/ai-six/py/ai_six/tools"],
  "memory_dir": "${HOME}/git/ai-six/memory/cli",
  "provider_config": {
    "openai": {
      "api_key": "${HOME}",
      "base_url": "https://www.freeai.com/api/v1",
      "default_model": "auto/coding:free"
    },
    "ollama": {"model": "qwen"}
  }
  // "enabled_tools": ["git"],
}"#;
        let config = Config::from_json_str(raw).unwrap();
        assert_eq!(
            config.memory_dir.as_deref().unwrap(),
            format!("{home}/git/ai-six/memory/cli").as_str()
        );
        let openai = config.openai().unwrap();
        assert_eq!(openai.api_key, home);
        assert_eq!(
            openai.base_url.as_deref(),
            Some("https://www.freeai.com/api/v1")
        );
    }

    #[test]
    fn expands_env_references() {
        let home = env::var("HOME").unwrap();
        assert_eq!(expand_env("$HOME/x"), format!("{home}/x"));
        assert_eq!(expand_env("${AI6_SURELY_UNSET_VAR}!"), "!");
        assert_eq!(expand_env("cost: $5"), "cost: $5");
    }

    #[test]
    fn filters_tools() {
        let mut config = Config::from_json_str(r#"{"default_model_id": "m"}"#).unwrap();
        assert!(config.tool_enabled("bash"));
        config.disabled_tools = Some(vec!["bash".into()]);
        assert!(!config.tool_enabled("bash"));
        assert!(config.openai().is_err());
        assert!(
            Config::from_json_str(
                r#"{"default_model_id": "m", "enabled_tools": [], "disabled_tools": []}"#
            )
            .is_err()
        );
    }
}
