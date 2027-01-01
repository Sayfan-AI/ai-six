//! Build an [`Agent`] from a [`Config`]: provider, built-in tools, MCP servers, sub-agents and
//! session. Problems with optional parts (an MCP server that won't start) become warnings.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::a2a::{A2aClient, a2a_tools};
use crate::agent::Agent;
use crate::config::Config;
use crate::mcp::{McpClient, script_command, server_tools};
use crate::message::ToolCall;
use crate::provider::OpenAIProvider;
use crate::session::Session;
use crate::tool::{Tool, str_arg};
use crate::tools::builtin_tools;

/// Called for every tool call a sub-agent makes, with the sub-agent's name.
pub type ToolObserver = Arc<dyn Fn(&str, &ToolCall, &str) + Send + Sync>;

pub struct BuildOptions {
    /// Working directory for the built-in tools.
    pub cwd: PathBuf,
    /// Relative `memory_dir` values are resolved against this directory.
    pub config_dir: PathBuf,
    pub observer: Option<ToolObserver>,
}

impl BuildOptions {
    pub fn new(cwd: impl Into<PathBuf>, config_dir: impl Into<PathBuf>) -> Self {
        BuildOptions {
            cwd: cwd.into(),
            config_dir: config_dir.into(),
            observer: None,
        }
    }
}

pub struct Built {
    pub agent: Agent,
    pub warnings: Vec<String>,
}

pub fn memory_dir(config: &Config, config_dir: &Path) -> PathBuf {
    match config.memory_dir.as_deref().filter(|d| !d.is_empty()) {
        Some(dir) if Path::new(dir).is_absolute() => PathBuf::from(dir),
        Some(dir) => config_dir.join(dir),
        None => config_dir.join("memory"),
    }
}

pub fn build_agent(config: &Config, options: &BuildOptions) -> Result<Built> {
    let mut warnings = Vec::new();
    let openai = config.openai()?;
    let provider = OpenAIProvider::new(openai.api_key, openai.base_url.as_deref())?;

    let mut tools: Vec<Box<dyn Tool>> = builtin_tools(&options.cwd);
    tools.extend(mcp_tools(config, &mut warnings));
    let a2a_clients: Vec<_> = config
        .a2a_servers
        .iter()
        .filter_map(|server| match A2aClient::discover(server) {
            Ok(client) => Some(client),
            Err(e) => {
                warnings.push(format!("A2A server {} unavailable: {e:#}", server.name));
                None
            }
        })
        .collect();
    tools.extend(a2a_tools(&a2a_clients));
    for sub_config in &config.agents {
        match build_agent(sub_config, options) {
            Ok(built) => {
                warnings.extend(
                    built
                        .warnings
                        .into_iter()
                        .map(|w| format!("agent {}: {w}", sub_config.name)),
                );
                tools.push(Box::new(AgentTool::new(
                    built.agent,
                    &sub_config.description,
                    options.observer.clone(),
                )));
            }
            Err(e) => warnings.push(format!("skipping agent {}: {e:#}", sub_config.name)),
        }
    }
    let mut seen = HashSet::new();
    tools.retain(|t| {
        let unique = seen.insert(t.name().to_string());
        if !unique {
            warnings.push(format!("skipping duplicate tool {}", t.name()));
        }
        unique && config.tool_enabled(t.name())
    });

    let memory_dir = memory_dir(config, &options.config_dir);
    fs::create_dir_all(&memory_dir)
        .with_context(|| format!("cannot create memory directory {}", memory_dir.display()))?;
    let session = match config.session_id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => Session::load(&memory_dir, id).unwrap_or_else(|e| {
            warnings.push(format!("starting a new session: {e:#}"));
            Session::new(&memory_dir)
        }),
        None => Session::new(&memory_dir),
    };

    let mut agent = Agent::new(
        Box::new(provider),
        &config.default_model_id,
        tools,
        session,
        config.system_prompt.clone(),
    );
    agent.name = config.name.clone();
    agent.retain_memory_tools(|name| config.tool_enabled(name));
    agent.summary_threshold_ratio = config.summary_threshold_ratio;
    if let Some(size) = config.context_window_size {
        agent.context_window = size;
    }
    Ok(Built { agent, warnings })
}

fn mcp_tools(config: &Config, warnings: &mut Vec<String>) -> Vec<Box<dyn Tool>> {
    let mut clients = Vec::new();
    for dir in &config.mcp_tools_dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            warnings.push(format!("MCP tools directory not found: {dir}"));
            continue;
        };
        let mut scripts: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        scripts.sort();
        for script in scripts {
            let Some((command, args)) = script_command(&script) else {
                continue;
            };
            let name = script.display().to_string();
            clients.push((
                name.clone(),
                McpClient::connect_stdio(&name, &command, &args, &[]),
            ));
        }
    }
    for server in &config.mcp_servers {
        let name = if server.name.is_empty() {
            server.command.clone()
        } else {
            server.name.clone()
        };
        let env: Vec<(String, String)> = server
            .env
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    v.as_str().map_or_else(|| v.to_string(), str::to_string),
                )
            })
            .collect();
        clients.push((
            name.clone(),
            McpClient::connect_stdio(&name, &server.command, &server.args, &env),
        ));
    }
    for server in &config.remote_mcp_servers {
        let name = if server.name.is_empty() {
            server.url.clone()
        } else {
            server.name.clone()
        };
        clients.push((name.clone(), McpClient::connect_http(&name, &server.url)));
    }

    let mut tools = Vec::new();
    for (name, client) in clients {
        match client.and_then(|c| server_tools(&c)) {
            Ok(server_tools) => tools.extend(server_tools),
            Err(e) => warnings.push(format!("MCP server {name} unavailable: {e:#}")),
        }
    }
    tools
}

/// A sub-agent exposed as a tool named `agent_<name>`, as in the Python version.
pub struct AgentTool {
    tool_name: String,
    description: String,
    agent: Mutex<Agent>,
    observer: Option<ToolObserver>,
}

impl AgentTool {
    pub fn new(agent: Agent, description: &str, observer: Option<ToolObserver>) -> Self {
        AgentTool {
            tool_name: format!("agent_{}", agent.name),
            description: format!("Send a message to the {} agent. {description}", agent.name)
                .trim()
                .to_string(),
            agent: Mutex::new(agent),
            observer,
        }
    }
}

impl Tool for AgentTool {
    fn name(&self) -> &str {
        &self.tool_name
    }

    fn description(&self) -> String {
        self.description.clone()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {"message": {"type": "string", "description": "The message to send to the agent"}},
            "required": ["message"],
        })
    }

    fn run(&self, args: &Value) -> Result<String> {
        let message = str_arg(args, "message")?;
        let mut agent = self
            .agent
            .lock()
            .map_err(|_| anyhow::anyhow!("agent is unavailable after an earlier failure"))?;
        let name = agent.name.clone();
        let observer = self.observer.clone();
        agent.send(message, &mut |_| {}, &mut |call, result| {
            if let Some(observer) = &observer {
                observer(&name, call, result);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_sub_agents_and_mcp_tools() {
        let dir = tempfile::tempdir().unwrap();
        let mcp_dir = dir.path().join("mcp");
        fs::create_dir(&mcp_dir).unwrap();
        fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/examples/mcp_notes/notes_server.py"
            ),
            mcp_dir.join("notes_server.py"),
        )
        .unwrap();
        fs::write(mcp_dir.join("README.md"), "not a server").unwrap();
        let config = Config::from_value(json!({
            "default_model_id": "m",
            "memory_dir": "memory",
            "system_prompt": "You coordinate.",
            "provider_config": {"openai": {"api_key": "k", "base_url": "http://localhost:1"}},
            "mcp_tools_dirs": [mcp_dir],
            "mcp_servers": [{"name": "broken", "command": "/nonexistent/server"}],
            "disabled_tools": ["fail"],
            "agents": [{"name": "dev", "description": "Writes code.", "enabled_tools": ["bash"]}],
        }))
        .unwrap();
        let built = build_agent(&config, &BuildOptions::new(dir.path(), dir.path())).unwrap();

        let names = built.agent.tool_names();
        for expected in [
            "bash",
            "edit_file",
            "add_note",
            "list_notes",
            "agent_dev",
            "list_sessions",
        ] {
            assert!(names.contains(&expected), "missing {expected} in {names:?}");
        }
        assert!(!names.contains(&"fail"));
        // The broken server is reported for the agent and for the sub-agent that inherits it
        assert_eq!(built.warnings.len(), 2, "{:?}", built.warnings);
        assert!(built.warnings.iter().all(|w| w.contains("broken")));
        assert!(built.warnings.iter().any(|w| w.starts_with("agent dev: ")));
        assert!(dir.path().join("memory").is_dir());
        assert_eq!(
            built.agent.session.messages[0].content.as_deref(),
            Some("You coordinate.")
        );
    }

    #[test]
    fn enabled_tools_also_limit_session_tools() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::from_value(json!({
            "default_model_id": "m",
            "memory_dir": "memory",
            "provider_config": {"openai": {"api_key": "k", "base_url": "http://localhost:1"}},
            "enabled_tools": ["read_file", "get_session_id"],
        }))
        .unwrap();
        let mut agent = build_agent(&config, &BuildOptions::new(dir.path(), dir.path()))
            .unwrap()
            .agent;
        assert_eq!(agent.tool_names(), vec!["read_file", "get_session_id"]);
        let call = crate::message::ToolCall {
            id: "1".into(),
            name: "list_sessions".into(),
            arguments: "{}".into(),
            required: vec![],
        };
        assert!(agent.execute(&call).contains("unknown tool"));
    }
}
