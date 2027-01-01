//! A synchronous A2A (Agent2Agent) client over JSON-RPC. As in the Python version, each skill
//! in a server's agent card becomes a tool named `<server>_<skill>`. Long-running tasks are
//! polled until they finish or `task_timeout` passes; `a2a_task_status` and `a2a_task_cancel`
//! handle tasks that are still running after that.
//! Spec: https://a2a-protocol.org/latest/specification/

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::config::A2aServer;
use crate::tool::{Tool, str_arg};

const POLL_INTERVAL: Duration = Duration::from_secs(2);
const DEFAULT_REQUEST_TIMEOUT_SECS: f64 = 30.0;
const DEFAULT_TASK_TIMEOUT_SECS: u64 = 300;
const CARD_PATHS: &[&str] = &["/.well-known/agent-card.json", "/.well-known/agent.json"];

pub struct A2aClient {
    pub server_name: String,
    endpoint: String,
    api_key: Option<String>,
    client: Client,
    task_timeout: Duration,
    poll_interval: Duration,
    pub card: Value,
}

impl A2aClient {
    /// Fetch the server's agent card and prepare a client for its JSON-RPC endpoint.
    pub fn discover(server: &A2aServer) -> Result<Arc<Self>> {
        let request_timeout = server.timeout.unwrap_or(DEFAULT_REQUEST_TIMEOUT_SECS);
        let client = Client::builder()
            .timeout(Duration::from_secs_f64(request_timeout.max(1.0)))
            .build()?;
        let base = server.url.trim_end_matches('/');
        let api_key = server.api_key.clone().filter(|k| !k.trim().is_empty());
        let mut last_error = None;
        for path in CARD_PATHS {
            let mut request = client.get(format!("{base}{path}"));
            if let Some(key) = &api_key {
                request = request.bearer_auth(key);
            }
            match request.send().and_then(|r| r.error_for_status()) {
                Ok(response) => {
                    let card: Value = response.json().context("invalid agent card")?;
                    let endpoint = card
                        .get("url")
                        .and_then(Value::as_str)
                        .filter(|u| !u.is_empty())
                        .unwrap_or(base)
                        .to_string();
                    return Ok(Arc::new(A2aClient {
                        server_name: server.name.clone(),
                        endpoint,
                        api_key,
                        client,
                        task_timeout: Duration::from_secs(
                            server.task_timeout.unwrap_or(DEFAULT_TASK_TIMEOUT_SECS),
                        ),
                        poll_interval: POLL_INTERVAL,
                        card,
                    }));
                }
                Err(e) => last_error = Some(e),
            }
        }
        Err(anyhow!(
            "cannot fetch the agent card from {base}: {}",
            last_error.map(|e| e.to_string()).unwrap_or_default()
        ))
    }

    fn rpc(&self, method: &str, params: Value) -> Result<Value> {
        let mut request = self.client.post(&self.endpoint).json(&json!({
            "jsonrpc": "2.0", "id": Uuid::new_v4().to_string(), "method": method, "params": params,
        }));
        if let Some(key) = &self.api_key {
            request = request.bearer_auth(key);
        }
        let response = request
            .send()
            .with_context(|| format!("A2A request to {} failed", self.endpoint))?;
        let status = response.status();
        let body: Value = response
            .json()
            .with_context(|| format!("invalid A2A response ({status})"))?;
        if let Some(error) = body.get("error") {
            bail!(
                "A2A error {}: {}",
                error.get("code").unwrap_or(&Value::Null),
                error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error")
            );
        }
        body.get("result")
            .cloned()
            .ok_or_else(|| anyhow!("A2A response has no result ({status})"))
    }

    /// Send a text message, optionally continuing a task, and wait for the outcome.
    pub fn send(&self, text: &str, task_id: Option<&str>) -> Result<String> {
        let mut message = json!({
            "kind": "message",
            "role": "user",
            "messageId": Uuid::new_v4().to_string(),
            "parts": [{"kind": "text", "text": text}],
        });
        if let Some(id) = task_id {
            message["taskId"] = json!(id);
        }
        let result = self.rpc(
            "message/send",
            json!({"message": message, "configuration": {"blocking": true}}),
        )?;
        if result.get("kind").and_then(Value::as_str) == Some("message") {
            return Ok(parts_text(&result["parts"]));
        }
        self.wait(result)
    }

    fn wait(&self, mut task: Value) -> Result<String> {
        let deadline = Instant::now() + self.task_timeout;
        loop {
            let state = task_state(&task);
            if !matches!(state, "submitted" | "working" | "unknown") || Instant::now() >= deadline {
                return Ok(describe_task(&task));
            }
            thread::sleep(self.poll_interval);
            let id = task_id(&task)?;
            task = self.rpc("tasks/get", json!({"id": id}))?;
        }
    }

    pub fn task_status(&self, id: &str) -> Result<String> {
        Ok(describe_task(&self.rpc("tasks/get", json!({"id": id}))?))
    }

    pub fn cancel_task(&self, id: &str) -> Result<String> {
        Ok(describe_task(&self.rpc("tasks/cancel", json!({"id": id}))?))
    }

    /// `(skill name, description)` for each skill in the agent card.
    pub fn skills(&self) -> Vec<(String, String)> {
        self.card
            .get("skills")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|skill| {
                let name = skill
                    .get("name")
                    .or_else(|| skill.get("id"))
                    .and_then(Value::as_str)?;
                let description = skill
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                Some((name.to_string(), description.to_string()))
            })
            .collect()
    }
}

fn task_state(task: &Value) -> &str {
    task.pointer("/status/state")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
}

fn task_id(task: &Value) -> Result<&str> {
    task.get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("A2A task has no id"))
}

fn parts_text(parts: &Value) -> String {
    parts
        .as_array()
        .into_iter()
        .flatten()
        .map(|part| match part.get("kind").and_then(Value::as_str) {
            Some("text") => part["text"].as_str().unwrap_or_default().to_string(),
            Some("data") => part.get("data").unwrap_or(&Value::Null).to_string(),
            Some("file") => format!(
                "[file {}]",
                part.pointer("/file/name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
            ),
            _ => part.to_string(),
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// A task's state, status message and artifacts as text for the model.
fn describe_task(task: &Value) -> String {
    let id = task.get("id").and_then(Value::as_str).unwrap_or("?");
    let state = task_state(task);
    let mut sections = vec![format!("[A2A task {id}: {state}]")];
    if let Some(parts) = task.pointer("/status/message/parts") {
        let text = parts_text(parts);
        if !text.is_empty() {
            sections.push(text);
        }
    }
    for artifact in task
        .get("artifacts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let text = parts_text(&artifact["parts"]);
        if !text.is_empty() {
            sections.push(text);
        }
    }
    match state {
        "input-required" | "auth-required" => sections.push(format!(
            "The agent needs more input: reply with task_id {id} to continue."
        )),
        "submitted" | "working" => sections.push(format!(
            "Still running: check it later with a2a_task_status (task_id {id})."
        )),
        _ => {}
    }
    sections.join("\n")
}

/// Tool names allow letters, digits, `_` and `-`, up to 64 characters.
fn tool_name(server: &str, skill: &str) -> String {
    let name: String = format!("{server}_{skill}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    name.chars().take(64).collect()
}

pub struct A2aSkillTool {
    client: Arc<A2aClient>,
    name: String,
    description: String,
}

impl Tool for A2aSkillTool {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> String {
        self.description.clone()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "message": {"type": "string", "description": "Natural language request for the skill"},
                "task_id": {"type": "string", "description": "Optional: ID of an existing task to continue"},
            },
            "required": ["message"],
        })
    }

    fn run(&self, args: &Value) -> Result<String> {
        let task_id = args
            .get("task_id")
            .and_then(Value::as_str)
            // Models sometimes fill optional fields with placeholders
            .filter(|id| !matches!(id.trim().to_lowercase().as_str(), "" | "none" | "null"));
        self.client.send(str_arg(args, "message")?, task_id)
    }
}

enum TaskAction {
    Status,
    Cancel,
}

pub struct A2aTaskTool {
    clients: Vec<Arc<A2aClient>>,
    action: TaskAction,
}

impl Tool for A2aTaskTool {
    fn name(&self) -> &str {
        match self.action {
            TaskAction::Status => "a2a_task_status",
            TaskAction::Cancel => "a2a_task_cancel",
        }
    }

    fn description(&self) -> String {
        let servers: Vec<&str> = self
            .clients
            .iter()
            .map(|c| c.server_name.as_str())
            .collect();
        match self.action {
            TaskAction::Status => format!(
                "Check the status and results of an A2A task. Servers: {}.",
                servers.join(", ")
            ),
            TaskAction::Cancel => {
                format!(
                    "Cancel a running A2A task. Servers: {}.",
                    servers.join(", ")
                )
            }
        }
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "server": {"type": "string", "description": "Name of the A2A server that runs the task"},
                "task_id": {"type": "string", "description": "ID of the task"},
            },
            "required": ["server", "task_id"],
        })
    }

    fn run(&self, args: &Value) -> Result<String> {
        let server = str_arg(args, "server")?;
        let task_id = str_arg(args, "task_id")?;
        let client = self
            .clients
            .iter()
            .find(|c| c.server_name == server)
            .ok_or_else(|| anyhow!("unknown A2A server '{server}'"))?;
        match self.action {
            TaskAction::Status => client.task_status(task_id),
            TaskAction::Cancel => client.cancel_task(task_id),
        }
    }
}

/// Skill tools for each server, plus the task tools if there are any servers.
pub fn a2a_tools(clients: &[Arc<A2aClient>]) -> Vec<Box<dyn Tool>> {
    let mut tools: Vec<Box<dyn Tool>> = Vec::new();
    for client in clients {
        for (skill, description) in client.skills() {
            tools.push(Box::new(A2aSkillTool {
                client: client.clone(),
                name: tool_name(&client.server_name, &skill),
                description: if description.is_empty() {
                    format!("{skill} skill of the {} agent", client.server_name)
                } else {
                    description
                },
            }));
        }
    }
    if !clients.is_empty() {
        for action in [TaskAction::Status, TaskAction::Cancel] {
            tools.push(Box::new(A2aTaskTool {
                clients: clients.to_vec(),
                action,
            }));
        }
    }
    tools
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};

    struct EchoAgent {
        child: Child,
        url: String,
    }

    impl Drop for EchoAgent {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn echo_agent() -> EchoAgent {
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/a2a_echo/echo_agent.py"
        );
        let mut child = Command::new("python3")
            .arg(script)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let port = line
            .trim()
            .strip_prefix("listening on ")
            .unwrap()
            .to_string();
        EchoAgent {
            child,
            url: format!("http://127.0.0.1:{port}"),
        }
    }

    fn server(url: &str) -> A2aServer {
        A2aServer {
            name: "echo".into(),
            url: url.into(),
            timeout: None,
            api_key: None,
            task_timeout: None,
        }
    }

    #[test]
    fn calls_skills_and_follows_tasks() {
        let agent = echo_agent();
        let client = A2aClient::discover(&server(&agent.url)).unwrap();
        let tools = a2a_tools(std::slice::from_ref(&client));
        let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        assert_eq!(
            names,
            vec!["echo_Echo_Text", "a2a_task_status", "a2a_task_cancel"]
        );

        let out = tools[0].run(&json!({"message": "hi"})).unwrap();
        assert!(out.ends_with(": completed]\necho: hi"), "{out}");

        // Polls a working task until it completes
        let start = Instant::now();
        let out = tools[0].run(&json!({"message": "slow hi"})).unwrap();
        assert!(out.ends_with(": completed]\necho: slow hi"), "{out}");
        assert!(start.elapsed() >= Duration::from_secs(3));

        // Input required, then a follow-up on the same task
        let out = tools[0].run(&json!({"message": "clarify"})).unwrap();
        assert!(
            out.contains("input-required") && out.contains("Which language"),
            "{out}"
        );
        let id = out
            .strip_prefix("[A2A task ")
            .and_then(|rest| rest.split(':').next())
            .unwrap();
        let out = tools[0]
            .run(&json!({"message": "English", "task_id": id}))
            .unwrap();
        assert!(out.ends_with("echo (follow-up): English"), "{out}");

        let out = tools[2]
            .run(&json!({"server": "echo", "task_id": id}))
            .unwrap();
        assert!(out.contains(": canceled]"), "{out}");
        assert!(
            tools[1]
                .run(&json!({"server": "echo", "task_id": "nope"}))
                .is_err()
        );
    }

    #[test]
    fn reports_unreachable_servers() {
        assert!(A2aClient::discover(&server("http://127.0.0.1:1")).is_err());
    }

    #[test]
    fn normalizes_tool_names() {
        assert_eq!(
            tool_name("kind-k8s-ai", "Kubernetes Operations (kubectl)"),
            "kind-k8s-ai_Kubernetes_Operations__kubectl_"
        );
    }
}
