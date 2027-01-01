//! Agent configuration, read from the same files as the Python version (JSON, YAML or TOML,
//! chosen by extension). Keys the Rust version doesn't use, such as `tools_dirs` (Python tool
//! modules) and `checkpoint_interval` (Rust saves after every step), are ignored.

use std::env;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Map, Value};

/// Keys a sub-agent inherits from its parent unless it sets them itself, as in the Python version.
const INHERITED_KEYS: &[&str] = &[
    "default_model_id",
    "tools_dirs",
    "mcp_tools_dirs",
    "memory_dir",
    "system_prompt",
    "checkpoint_interval",
    "summary_threshold_ratio",
    "context_window_size",
    "tool_config",
    "provider_config",
    "remote_mcp_servers",
    "mcp_servers",
    "a2a_servers",
    "enabled_tools",
    "disabled_tools",
];

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub default_model_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub memory_dir: Option<String>,
    /// Resume this session on startup if it exists.
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub provider_config: Map<String, Value>,
    #[serde(default)]
    pub enabled_tools: Option<Vec<String>>,
    #[serde(default)]
    pub disabled_tools: Option<Vec<String>>,
    /// Summarize and start a new session when a request uses this share of the context window.
    #[serde(default = "default_summary_threshold_ratio")]
    pub summary_threshold_ratio: f64,
    /// Overrides the built-in context window table for the model.
    #[serde(default)]
    pub context_window_size: Option<u64>,
    /// Directories of local MCP server scripts (.py, .sh, .js), one server per file.
    #[serde(default)]
    pub mcp_tools_dirs: Vec<String>,
    /// Remote MCP servers using the streamable HTTP transport.
    #[serde(default)]
    pub remote_mcp_servers: Vec<RemoteMcpServer>,
    /// Local MCP servers started with an explicit command (Rust version only).
    #[serde(default)]
    pub mcp_servers: Vec<McpServerCommand>,
    /// A2A agents; each skill in an agent's card becomes a `<name>_<skill>` tool.
    #[serde(default)]
    pub a2a_servers: Vec<A2aServer>,
    /// Sub-agents, exposed to this agent as `agent_<name>` tools.
    #[serde(default)]
    pub agents: Vec<Config>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RemoteMcpServer {
    #[serde(default)]
    pub name: String,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct A2aServer {
    pub name: String,
    pub url: String,
    /// Seconds per HTTP request (default 30).
    #[serde(default)]
    pub timeout: Option<f64>,
    /// Sent as a bearer token if set.
    #[serde(default)]
    pub api_key: Option<String>,
    /// Seconds to wait for a running task before handing back its ID (default 300).
    #[serde(default)]
    pub task_timeout: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct McpServerCommand {
    #[serde(default)]
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: Map<String, Value>,
}

fn default_summary_threshold_ratio() -> f64 {
    0.8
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
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let value = match extension.as_str() {
            "yaml" | "yml" => serde_norway::from_str::<Value>(&raw).map_err(anyhow::Error::from),
            "toml" => toml::from_str::<Value>(&raw).map_err(anyhow::Error::from),
            _ => parse_json_with_comments(&raw),
        }
        .with_context(|| format!("invalid config {}", path.display()))?;
        Self::from_value(value).with_context(|| format!("invalid config {}", path.display()))
    }

    /// Parse JSON config, allowing whole-line `//` comments.
    pub fn from_json_str(raw: &str) -> Result<Self> {
        Self::from_value(parse_json_with_comments(raw)?)
    }

    /// Expand `${VAR}` / `$VAR` references (unset variables expand to "", as in Python), apply
    /// sub-agent inheritance, and validate.
    pub fn from_value(mut value: Value) -> Result<Self> {
        interpolate_env(&mut value);
        apply_inheritance(&mut value);
        let config: Config = serde_json::from_value(value)?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        if self.enabled_tools.is_some() && self.disabled_tools.is_some() {
            bail!("you can only have one of enabled_tools or disabled_tools");
        }
        if self.default_model_id.trim().is_empty() {
            bail!("default_model_id must be set");
        }
        if !(self.summary_threshold_ratio > 0.0 && self.summary_threshold_ratio <= 1.0) {
            bail!("summary_threshold_ratio must be in (0, 1]");
        }
        for agent in &self.agents {
            if agent.name.trim().is_empty() {
                bail!("every entry in agents needs a name");
            }
            agent.validate()?;
        }
        Ok(())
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

fn parse_json_with_comments(raw: &str) -> Result<Value> {
    let without_comments: String = raw
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(serde_json::from_str(&without_comments)?)
}

/// Fill each sub-agent's missing inheritable keys from its parent, recursively.
fn apply_inheritance(config: &mut Value) {
    let Some(object) = config.as_object_mut() else {
        return;
    };
    let inherited: Vec<(String, Value)> = INHERITED_KEYS
        .iter()
        .filter_map(|&key| object.get(key).map(|v| (key.to_string(), v.clone())))
        .collect();
    let Some(Value::Array(agents)) = object.get_mut("agents") else {
        return;
    };
    for agent in agents.iter_mut() {
        if let Some(agent_object) = agent.as_object_mut() {
            for (key, value) in &inherited {
                // A sub-agent that sets one tool filter doesn't inherit the other one
                let other = match key.as_str() {
                    "enabled_tools" => Some("disabled_tools"),
                    "disabled_tools" => Some("enabled_tools"),
                    _ => None,
                };
                if other.is_some_and(|k| agent_object.contains_key(k)) {
                    continue;
                }
                agent_object
                    .entry(key.clone())
                    .or_insert_with(|| value.clone());
            }
        }
        apply_inheritance(agent);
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
  },
  "a2a_servers": [{"name": "kind-k8s-ai", "url": "http://localhost:9999", "timeout": 30.0}]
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
        assert_eq!(config.summary_threshold_ratio, 0.8);
        assert_eq!(config.a2a_servers[0].timeout, Some(30.0));
    }

    #[test]
    fn sub_agents_inherit_from_parents() {
        let yaml = r#"
default_model_id: parent-model
memory_dir: /tmp/parent
system_prompt: parent prompt
enabled_tools: [bash]
provider_config:
  openai:
    api_key: key
agents:
  - name: dev
    description: developer
    system_prompt: dev prompt
    agents:
      - name: helper
        default_model_id: helper-model
  - name: tester
    enabled_tools: [read_file]
"#;
        let value: Value = serde_norway::from_str(yaml).unwrap();
        let config = Config::from_value(value).unwrap();
        let dev = &config.agents[0];
        assert_eq!(dev.default_model_id, "parent-model");
        assert_eq!(dev.system_prompt.as_deref(), Some("dev prompt"));
        assert_eq!(dev.memory_dir.as_deref(), Some("/tmp/parent"));
        assert_eq!(dev.openai().unwrap().api_key, "key");
        let helper = &dev.agents[0];
        assert_eq!(helper.default_model_id, "helper-model");
        assert_eq!(helper.system_prompt.as_deref(), Some("dev prompt"));
        assert!(config.agents[1].tool_enabled("read_file"));
        assert!(!config.agents[1].tool_enabled("bash"));
        assert!(config.agents[1].agents.is_empty());
    }

    #[test]
    fn reads_yaml_and_toml_files() {
        let dir = tempfile::tempdir().unwrap();
        let yaml = dir.path().join("c.yaml");
        fs::write(&yaml, "default_model_id: m\nmcp_servers:\n  - name: notes\n    command: python3\n    args: [server.py]\n").unwrap();
        let config = Config::from_file(&yaml).unwrap();
        assert_eq!(config.mcp_servers[0].args, vec!["server.py"]);
        let toml_path = dir.path().join("c.toml");
        fs::write(
            &toml_path,
            "default_model_id = \"m\"\n[[remote_mcp_servers]]\nname = \"r\"\nurl = \"http://localhost:8000/mcp\"\n",
        )
        .unwrap();
        let config = Config::from_file(&toml_path).unwrap();
        assert_eq!(
            config.remote_mcp_servers[0].url,
            "http://localhost:8000/mcp"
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
    fn validates_and_filters_tools() {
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
        assert!(Config::from_json_str(r#"{"default_model_id": "m", "agents": [{}]}"#).is_err());
    }
}
