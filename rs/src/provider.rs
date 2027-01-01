//! LLM providers. [`OpenAIProvider`] speaks the OpenAI Chat Completions API, so it also works
//! with OpenAI-compatible services such as FreeAI (https://www.freeai.com/api/v1) and Ollama
//! (http://localhost:11434/v1).

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::message::{Message, ToolCall, Usage};

pub trait LlmProvider: Send + Sync {
    /// Stream one model turn, calling `on_chunk` with each piece of text as it arrives, and
    /// return the complete assistant message (text, tool calls and usage).
    fn stream(
        &self,
        messages: &[Message],
        tools: &[Value],
        model: &str,
        on_chunk: &mut dyn FnMut(&str),
    ) -> Result<Message>;
}

pub struct OpenAIProvider {
    client: Client,
    base_url: String,
    api_key: String,
}

impl OpenAIProvider {
    pub const DEFAULT_BASE_URL: &'static str = "https://api.openai.com/v1";

    pub fn new(api_key: impl Into<String>, base_url: Option<&str>) -> Result<Self> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(600))
            .build()
            .context("building HTTP client")?;
        Ok(OpenAIProvider {
            client,
            base_url: base_url
                .unwrap_or(Self::DEFAULT_BASE_URL)
                .trim_end_matches('/')
                .to_string(),
            api_key: api_key.into(),
        })
    }

    pub fn request_body(messages: &[Message], tools: &[Value], model: &str) -> Value {
        let mut body = json!({
            "model": model,
            "messages": messages.iter().map(Message::to_api).collect::<Vec<_>>(),
            "stream": true,
            "stream_options": {"include_usage": true},
        });
        if !tools.is_empty() {
            body["tools"] = Value::Array(tools.to_vec());
            body["tool_choice"] = json!("auto");
        }
        body
    }
}

impl LlmProvider for OpenAIProvider {
    fn stream(
        &self,
        messages: &[Message],
        tools: &[Value],
        model: &str,
        on_chunk: &mut dyn FnMut(&str),
    ) -> Result<Message> {
        let response = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .bearer_auth(&self.api_key)
            .json(&Self::request_body(messages, tools, model))
            .send()
            .with_context(|| format!("request to {} failed", self.base_url))?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().unwrap_or_default();
            bail!("LLM API returned {status}: {}", body.trim());
        }
        parse_sse(BufReader::new(response), on_chunk)
    }
}

#[derive(Default)]
struct PartialToolCall {
    id: String,
    name: String,
    arguments: String,
}

/// Parse a Chat Completions server-sent event stream into one assistant message.
pub fn parse_sse<R: BufRead>(reader: R, on_chunk: &mut dyn FnMut(&str)) -> Result<Message> {
    let mut content = String::new();
    let mut usage = None;
    let mut calls: BTreeMap<u64, PartialToolCall> = BTreeMap::new();

    for line in reader.lines() {
        let line = line.context("reading LLM stream")?;
        let Some(data) = line.trim().strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            break;
        }
        if data.is_empty() {
            continue;
        }
        let chunk: Value =
            serde_json::from_str(data).with_context(|| format!("invalid stream chunk: {data}"))?;
        if let Some(error) = chunk.get("error") {
            bail!("LLM stream error: {error}");
        }
        if let Some(u) = chunk.get("usage").filter(|u| !u.is_null()) {
            usage = Some(Usage {
                input_tokens: u["prompt_tokens"].as_u64().unwrap_or(0),
                output_tokens: u["completion_tokens"].as_u64().unwrap_or(0),
            });
        }
        let Some(delta) = chunk.pointer("/choices/0/delta") else {
            continue;
        };
        if let Some(text) = delta.get("content").and_then(Value::as_str) {
            if !text.is_empty() {
                content.push_str(text);
                on_chunk(text);
            }
        }
        if let Some(deltas) = delta.get("tool_calls").and_then(Value::as_array) {
            for (position, tc) in deltas.iter().enumerate() {
                let index = tc
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(position as u64);
                let call = calls.entry(index).or_default();
                if let Some(id) = tc
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    call.id = id.to_string();
                }
                if let Some(function) = tc.get("function") {
                    if let Some(name) = function
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        call.name = name.to_string();
                    }
                    if let Some(arguments) = function.get("arguments").and_then(Value::as_str) {
                        call.arguments.push_str(arguments);
                    }
                }
            }
        }
    }

    let tool_calls = calls
        .into_values()
        .filter(|c| !c.name.is_empty())
        .map(|c| ToolCall {
            id: if c.id.is_empty() {
                format!("call_{}", Uuid::new_v4().simple())
            } else {
                c.id
            },
            name: c.name,
            arguments: if c.arguments.trim().is_empty() {
                "{}".into()
            } else {
                c.arguments
            },
            required: Vec::new(),
        })
        .collect();
    Ok(Message::assistant(content, tool_calls, usage))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_text_tool_calls_and_usage() {
        let stream = r#"data: {"choices":[{"index":0,"delta":{"role":"assistant","content":"Hel"}}]}

data: {"choices":[{"index":0,"delta":{"content":"lo"}}]}

: keep-alive comment
data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"bash","arguments":""}}]}}]}

data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"command\":"}}]}}]}

data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"pwd\"}"}},{"index":1,"function":{"name":"read_file"}}]}}]}

data: {"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}

data: {"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":7}}

data: [DONE]
"#;
        let mut chunks = Vec::new();
        let msg = parse_sse(stream.as_bytes(), &mut |c| chunks.push(c.to_string())).unwrap();
        assert_eq!(chunks, vec!["Hel", "lo"]);
        assert_eq!(msg.content.as_deref(), Some("Hello"));
        let calls = msg.tool_calls.unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].id, "call_1");
        assert_eq!(calls[0].arguments, r#"{"command":"pwd"}"#);
        assert_eq!(calls[1].name, "read_file");
        assert!(calls[1].id.starts_with("call_"));
        assert_eq!(calls[1].arguments, "{}");
        assert_eq!(
            msg.usage,
            Some(Usage {
                input_tokens: 12,
                output_tokens: 7
            })
        );
    }

    #[test]
    fn surfaces_stream_errors() {
        let stream = "data: {\"error\":{\"message\":\"boom\"}}\n";
        let err = parse_sse(stream.as_bytes(), &mut |_| {}).unwrap_err();
        assert!(err.to_string().contains("boom"));
    }

    #[test]
    fn request_body_includes_tools_only_when_present() {
        let messages = [Message::user("hi")];
        let body = OpenAIProvider::request_body(&messages, &[], "m");
        assert!(body.get("tools").is_none());
        assert_eq!(
            body["messages"][0],
            json!({"role": "user", "content": "hi"})
        );
        let body = OpenAIProvider::request_body(&messages, &[json!({"type": "function"})], "m");
        assert_eq!(body["tool_choice"], "auto");
    }
}
