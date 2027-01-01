//! A small synchronous MCP (Model Context Protocol) client for tools: the stdio transport for
//! local servers and the streamable HTTP transport for remote ones.
//! Spec: https://modelcontextprotocol.io/specification

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use reqwest::blocking::Client;
use serde_json::{Value, json};

use crate::tool::Tool;

pub const PROTOCOL_VERSION: &str = "2025-06-18";
const INIT_TIMEOUT: Duration = Duration::from_secs(15);
const CALL_TIMEOUT: Duration = Duration::from_secs(300);

trait Transport: Send {
    /// Send a JSON-RPC request and return its `result`.
    fn request(&mut self, id: u64, method: &str, params: Value, timeout: Duration)
    -> Result<Value>;
    fn notify(&mut self, method: &str, params: Value) -> Result<()>;
    fn set_protocol_version(&mut self, _version: &str) {}
}

fn jsonrpc(id: Option<u64>, method: &str, params: Value) -> Value {
    let mut msg = json!({"jsonrpc": "2.0", "method": method});
    if let Some(id) = id {
        msg["id"] = json!(id);
    }
    if !params.is_null() {
        msg["params"] = params;
    }
    msg
}

/// If `msg` is the response to request `id`, return its result or error.
fn match_response(msg: &Value, id: u64) -> Option<Result<Value>> {
    if msg.get("method").is_some() || msg.get("id").and_then(Value::as_u64) != Some(id) {
        return None;
    }
    Some(match msg.get("error") {
        Some(error) => Err(anyhow!(
            "MCP error {}: {}",
            error.get("code").unwrap_or(&Value::Null),
            error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error")
        )),
        None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
    })
}

struct StdioTransport {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
}

impl StdioTransport {
    fn spawn(command: &str, args: &[String], env: &[(String, String)]) -> Result<Self> {
        let mut child = Command::new(command)
            .args(args)
            .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("cannot start MCP server `{command}`"))?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(StdioTransport {
            child,
            stdin,
            lines,
        })
    }

    fn send(&mut self, msg: &Value) -> Result<()> {
        let mut line = serde_json::to_string(msg)?;
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .and_then(|_| self.stdin.flush())
            .context("MCP server closed its input")
    }
}

impl Transport for StdioTransport {
    fn request(
        &mut self,
        id: u64,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        self.send(&jsonrpc(Some(id), method, params))?;
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let line = match self.lines.recv_timeout(remaining) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => bail!(
                    "MCP server did not answer {method} within {}s",
                    timeout.as_secs()
                ),
                Err(RecvTimeoutError::Disconnected) => bail!("MCP server exited"),
            };
            // Servers may log to stdout; skip anything that isn't JSON-RPC
            let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            if let Some(result) = match_response(&msg, id) {
                return result;
            }
            // Answer server-to-client requests: ping, and "not supported" for anything else
            if let (Some(request_id), Some(request_method)) = (msg.get("id"), msg.get("method")) {
                let reply = if request_method == "ping" {
                    json!({"jsonrpc": "2.0", "id": request_id, "result": {}})
                } else {
                    json!({"jsonrpc": "2.0", "id": request_id,
                           "error": {"code": -32601, "message": "method not supported by client"}})
                };
                self.send(&reply)?;
            }
        }
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        self.send(&jsonrpc(None, method, params))
    }
}

impl Drop for StdioTransport {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct HttpTransport {
    client: Client,
    url: String,
    session_id: Option<String>,
    protocol_version: Option<String>,
}

impl HttpTransport {
    fn new(url: &str) -> Result<Self> {
        Ok(HttpTransport {
            client: Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .build()?,
            url: url.to_string(),
            session_id: None,
            protocol_version: None,
        })
    }

    fn post(&mut self, msg: &Value, timeout: Duration) -> Result<reqwest::blocking::Response> {
        let mut request = self
            .client
            .post(&self.url)
            .timeout(timeout)
            .header("Accept", "application/json, text/event-stream")
            .json(msg);
        if let Some(session_id) = &self.session_id {
            request = request.header("Mcp-Session-Id", session_id);
        }
        if let Some(version) = &self.protocol_version {
            request = request.header("MCP-Protocol-Version", version);
        }
        let response = request
            .send()
            .with_context(|| format!("MCP request to {} failed", self.url))?;
        if let Some(session_id) = response
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
        {
            self.session_id = Some(session_id.to_string());
        }
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().unwrap_or_default();
            bail!("MCP server returned {status}: {}", body.trim());
        }
        Ok(response)
    }
}

impl Transport for HttpTransport {
    fn request(
        &mut self,
        id: u64,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        let response = self.post(&jsonrpc(Some(id), method, params), timeout)?;
        let is_sse = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/event-stream"));
        if is_sse {
            for line in BufReader::new(response).lines() {
                let line = line.context("reading MCP event stream")?;
                let Some(data) = line.trim().strip_prefix("data:") else {
                    continue;
                };
                if let Ok(msg) = serde_json::from_str::<Value>(data.trim()) {
                    if let Some(result) = match_response(&msg, id) {
                        return result;
                    }
                }
            }
            bail!("MCP event stream ended without a response to {method}");
        }
        let body: Value = response.json().context("invalid MCP response")?;
        let messages = match body {
            Value::Array(items) => items,
            single => vec![single],
        };
        messages
            .iter()
            .find_map(|msg| match_response(msg, id))
            .unwrap_or_else(|| bail!("MCP response did not answer {method}"))
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<()> {
        self.post(&jsonrpc(None, method, params), INIT_TIMEOUT)
            .map(|_| ())
    }

    fn set_protocol_version(&mut self, version: &str) {
        self.protocol_version = Some(version.to_string());
    }
}

#[derive(Debug, Clone)]
pub struct McpToolInfo {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// A connected, initialized MCP server. Requests are serialized, so it can be shared.
pub struct McpClient {
    pub server_name: String,
    transport: Mutex<(Box<dyn Transport>, u64)>,
}

impl McpClient {
    /// Start a local server and speak MCP over its stdin/stdout.
    pub fn connect_stdio(
        server_name: &str,
        command: &str,
        args: &[String],
        env: &[(String, String)],
    ) -> Result<Arc<Self>> {
        Self::initialize(
            server_name,
            Box::new(StdioTransport::spawn(command, args, env)?),
        )
    }

    /// Connect to a remote server with the streamable HTTP transport.
    pub fn connect_http(server_name: &str, url: &str) -> Result<Arc<Self>> {
        Self::initialize(server_name, Box::new(HttpTransport::new(url)?))
    }

    fn initialize(server_name: &str, transport: Box<dyn Transport>) -> Result<Arc<Self>> {
        let client = McpClient {
            server_name: server_name.to_string(),
            transport: Mutex::new((transport, 0)),
        };
        let result = client.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "ai-six", "version": env!("CARGO_PKG_VERSION")},
            }),
            INIT_TIMEOUT,
        )?;
        let mut guard = client.transport.lock().unwrap();
        if let Some(version) = result.get("protocolVersion").and_then(Value::as_str) {
            guard.0.set_protocol_version(version);
        }
        guard.0.notify("notifications/initialized", Value::Null)?;
        drop(guard);
        Ok(Arc::new(client))
    }

    fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let mut guard = self.transport.lock().unwrap();
        guard.1 += 1;
        let id = guard.1;
        guard.0.request(id, method, params, timeout)
    }

    pub fn list_tools(&self) -> Result<Vec<McpToolInfo>> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(cursor) => json!({"cursor": cursor}),
                None => json!({}),
            };
            let result = self.request("tools/list", params, INIT_TIMEOUT)?;
            for tool in result
                .get("tools")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(name) = tool.get("name").and_then(Value::as_str) else {
                    continue;
                };
                tools.push(McpToolInfo {
                    name: name.to_string(),
                    description: tool
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    input_schema: tool
                        .get("inputSchema")
                        .cloned()
                        .unwrap_or_else(|| json!({"type": "object", "properties": {}})),
                });
            }
            match result.get("nextCursor").and_then(Value::as_str) {
                Some(next) if !next.is_empty() => cursor = Some(next.to_string()),
                _ => return Ok(tools),
            }
        }
    }

    /// Call a tool and return its content as text. Tool-level errors (`isError`) become `Err`.
    pub fn call_tool(&self, name: &str, arguments: &Value) -> Result<String> {
        let result = self.request(
            "tools/call",
            json!({"name": name, "arguments": arguments}),
            CALL_TIMEOUT,
        )?;
        let mut parts = Vec::new();
        for item in result
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
            parts.push(match kind {
                "text" => item["text"].as_str().unwrap_or_default().to_string(),
                "resource" => item
                    .pointer("/resource/text")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        format!(
                            "[resource {}]",
                            item.pointer("/resource/uri").unwrap_or(&Value::Null)
                        )
                    }),
                "image" | "audio" => format!(
                    "[{kind} {}]",
                    item.get("mimeType").and_then(Value::as_str).unwrap_or("")
                ),
                _ => item.to_string(),
            });
        }
        let mut text = parts.join("\n");
        if text.is_empty() {
            if let Some(structured) = result.get("structuredContent") {
                text = structured.to_string();
            }
        }
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            bail!(
                "{}",
                if text.is_empty() {
                    "tool failed"
                } else {
                    &text
                }
            );
        }
        Ok(text)
    }
}

/// A tool provided by an MCP server.
pub struct McpTool {
    client: Arc<McpClient>,
    info: McpToolInfo,
}

impl Tool for McpTool {
    fn name(&self) -> &str {
        &self.info.name
    }

    fn description(&self) -> String {
        if self.info.description.is_empty() {
            format!(
                "{} tool from MCP server {}",
                self.info.name, self.client.server_name
            )
        } else {
            self.info.description.clone()
        }
    }

    fn parameters(&self) -> Value {
        let mut schema = self.info.input_schema.clone();
        if schema.get("type").is_none() {
            schema["type"] = json!("object");
        }
        if schema.get("properties").is_none() {
            schema["properties"] = json!({});
        }
        schema
    }

    fn run(&self, args: &Value) -> Result<String> {
        self.client.call_tool(&self.info.name, args)
    }
}

/// Wrap every tool a server offers.
pub fn server_tools(client: &Arc<McpClient>) -> Result<Vec<Box<dyn Tool>>> {
    Ok(client
        .list_tools()?
        .into_iter()
        .map(|info| {
            Box::new(McpTool {
                client: client.clone(),
                info,
            }) as Box<dyn Tool>
        })
        .collect())
}

/// How to start a server script from `mcp_tools_dirs`, by extension, as in the Python version.
/// Python servers use `$AI6_MCP_PYTHON` (for example a venv's python), else `python3`.
pub fn script_command(path: &Path) -> Option<(String, Vec<String>)> {
    let interpreter = match path.extension()?.to_str()? {
        "py" => std::env::var("AI6_MCP_PYTHON").unwrap_or_else(|_| "python3".into()),
        "sh" => "bash".into(),
        "js" => "node".into(),
        _ => return None,
    };
    Some((interpreter, vec![path.to_string_lossy().into_owned()]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes_server() -> Arc<McpClient> {
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/mcp_notes/notes_server.py"
        );
        McpClient::connect_stdio("notes", "python3", &[script.to_string()], &[]).unwrap()
    }

    #[test]
    fn lists_and_calls_stdio_tools() {
        let client = notes_server();
        let tools = server_tools(&client).unwrap();
        let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        assert_eq!(names, vec!["add_note", "list_notes", "fail"]);
        assert_eq!(tools[0].parameters()["required"], json!(["text"]));

        assert_eq!(
            tools[0].run(&json!({"text": "buy milk"})).unwrap(),
            "Added note 1"
        );
        tools[0].run(&json!({"text": "ship ai-6"})).unwrap();
        assert_eq!(
            tools[1].run(&json!({})).unwrap(),
            "1. buy milk\n2. ship ai-6"
        );
        let err = tools[2].run(&json!({})).unwrap_err();
        assert_eq!(err.to_string(), "this tool always fails");
        let err = client.call_tool("nope", &json!({})).unwrap_err();
        assert!(err.to_string().contains("unknown tool"));
    }

    #[test]
    fn maps_script_extensions() {
        assert_eq!(
            script_command(Path::new("/x/s.sh")),
            Some(("bash".to_string(), vec!["/x/s.sh".to_string()]))
        );
        assert!(script_command(Path::new("/x/readme.md")).is_none());
    }
}
