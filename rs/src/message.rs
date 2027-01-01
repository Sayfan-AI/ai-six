//! Provider-agnostic conversation messages.
//!
//! The serde representation matches the session files written by the Python implementation
//! (`dataclasses.asdict` of `ai_six.object_model.message`), and [`Message::to_api`] produces the
//! OpenAI Chat Completions wire format.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
}

/// A tool call requested by the model. `arguments` is the raw JSON string from the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "ToolCallRepr")]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
    pub required: Vec<String>,
}

impl ToolCall {
    pub fn to_api(&self) -> Value {
        json!({
            "id": self.id,
            "type": "function",
            "function": {"name": self.name, "arguments": self.arguments},
        })
    }
}

/// Session files may hold tool calls in the flat Python format
/// (`{"id", "name", "arguments", "required"}`) or the nested OpenAI format
/// (`{"id", "function": {"name", "arguments"}}`), with arguments as a string or an object.
#[derive(Deserialize)]
#[serde(untagged)]
enum ToolCallRepr {
    Nested {
        #[serde(default)]
        id: String,
        function: FunctionRepr,
    },
    Flat {
        #[serde(default)]
        id: String,
        name: String,
        #[serde(default)]
        arguments: Value,
        #[serde(default)]
        required: Vec<String>,
    },
}

#[derive(Deserialize)]
struct FunctionRepr {
    #[serde(default)]
    name: String,
    #[serde(default)]
    arguments: Value,
}

fn arguments_to_string(value: Value) -> String {
    match value {
        Value::String(s) => s,
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

impl From<ToolCallRepr> for ToolCall {
    fn from(repr: ToolCallRepr) -> Self {
        match repr {
            ToolCallRepr::Nested { id, function } => ToolCall {
                id,
                name: function.name,
                arguments: arguments_to_string(function.arguments),
                required: Vec::new(),
            },
            ToolCallRepr::Flat {
                id,
                name,
                arguments,
                required,
            } => ToolCall {
                id,
                name,
                arguments: arguments_to_string(arguments),
                required,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl Message {
    fn new(role: Role, content: impl Into<String>) -> Self {
        Message {
            role,
            content: Some(content.into()),
            tool_calls: None,
            usage: None,
            name: None,
            tool_call_id: None,
        }
    }

    pub fn system(content: impl Into<String>) -> Self {
        Self::new(Role::System, content)
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self::new(Role::User, content)
    }

    pub fn assistant(
        content: impl Into<String>,
        tool_calls: Vec<ToolCall>,
        usage: Option<Usage>,
    ) -> Self {
        Message {
            tool_calls: (!tool_calls.is_empty()).then_some(tool_calls),
            usage,
            ..Self::new(Role::Assistant, content)
        }
    }

    pub fn tool(
        content: impl Into<String>,
        name: impl Into<String>,
        tool_call_id: impl Into<String>,
    ) -> Self {
        Message {
            name: Some(name.into()),
            tool_call_id: Some(tool_call_id.into()),
            ..Self::new(Role::Tool, content)
        }
    }

    /// OpenAI Chat Completions format. Internal fields (usage) and null values are omitted:
    /// strict OpenAI-compatible APIs reject replayed assistant messages with `"tool_calls": null`.
    pub fn to_api(&self) -> Value {
        let mut m = Map::new();
        m.insert(
            "role".into(),
            serde_json::to_value(self.role).expect("role serializes"),
        );
        match &self.content {
            Some(content) => {
                m.insert("content".into(), Value::String(content.clone()));
            }
            None if self.role != Role::Assistant => {
                m.insert("content".into(), Value::String(String::new()));
            }
            None => {}
        }
        if let Some(calls) = self.tool_calls.as_ref().filter(|c| !c.is_empty()) {
            m.insert(
                "tool_calls".into(),
                Value::Array(calls.iter().map(ToolCall::to_api).collect()),
            );
        }
        if self.role == Role::Tool {
            if let Some(name) = &self.name {
                m.insert("name".into(), Value::String(name.clone()));
            }
            if let Some(id) = &self.tool_call_id {
                m.insert("tool_call_id".into(), Value::String(id.clone()));
            }
        }
        Value::Object(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_python_session_messages() {
        // As written by the Python implementation's Session.save()
        let raw = r#"[
            {"content": "hi", "role": "user"},
            {"content": "", "role": "assistant",
             "tool_calls": [{"id": "tool_1", "name": "ls", "arguments": "{\"args\": \"-l\"}", "required": ["args"]}],
             "usage": {"input_tokens": 10, "output_tokens": 5}},
            {"content": "a.txt", "role": "tool", "name": "ls", "tool_call_id": "tool_1"},
            {"content": "done", "role": "assistant", "tool_calls": null, "usage": null},
            {"content": null, "role": "assistant",
             "tool_calls": [{"id": "c2", "function": {"name": "bash", "arguments": {"command": "pwd"}}}]}
        ]"#;
        let messages: Vec<Message> = serde_json::from_str(raw).unwrap();
        assert_eq!(messages.len(), 5);
        let call = &messages[1].tool_calls.as_ref().unwrap()[0];
        assert_eq!(call.name, "ls");
        assert_eq!(call.required, vec!["args"]);
        assert_eq!(messages[1].usage.as_ref().unwrap().input_tokens, 10);
        assert_eq!(messages[2].tool_call_id.as_deref(), Some("tool_1"));
        assert_eq!(messages[3].tool_calls, None);
        let nested = &messages[4].tool_calls.as_ref().unwrap()[0];
        assert_eq!(nested.name, "bash");
        assert_eq!(nested.arguments, r#"{"command":"pwd"}"#);
    }

    #[test]
    fn api_format_omits_nulls_and_usage() {
        let msg = Message::assistant("hello", vec![], Some(Usage::default()));
        assert_eq!(
            msg.to_api(),
            json!({"role": "assistant", "content": "hello"})
        );
    }

    #[test]
    fn api_format_for_tool_calls_and_results() {
        let call = ToolCall {
            id: "c1".into(),
            name: "bash".into(),
            arguments: "{}".into(),
            required: vec![],
        };
        let msg = Message::assistant("", vec![call], None);
        assert_eq!(
            msg.to_api(),
            json!({"role": "assistant", "content": "",
                   "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "bash", "arguments": "{}"}}]})
        );
        assert_eq!(
            Message::tool("out", "bash", "c1").to_api(),
            json!({"role": "tool", "content": "out", "name": "bash", "tool_call_id": "c1"})
        );
    }

    #[test]
    fn session_format_round_trips() {
        let msg = Message::tool("out", "bash", "c1");
        let text = serde_json::to_string(&msg).unwrap();
        assert_eq!(serde_json::from_str::<Message>(&text).unwrap(), msg);
    }
}
