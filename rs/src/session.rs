//! Conversation sessions, stored as `<memory_dir>/<session_id>.json` in the same format as the
//! Python implementation.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::ser::{PrettyFormatter, Serializer};
use uuid::Uuid;

use crate::message::{Message, Usage};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub session_id: String,
    pub title: String,
    pub messages: Vec<Message>,
    #[serde(default)]
    pub usage: Usage,
    #[serde(skip)]
    pub memory_dir: PathBuf,
}

impl Session {
    pub fn new(memory_dir: &Path) -> Self {
        let session_id = Uuid::new_v4().to_string();
        Session {
            title: format!("Untitled session ~{session_id}"),
            session_id,
            messages: Vec::new(),
            usage: Usage::default(),
            memory_dir: memory_dir.to_path_buf(),
        }
    }

    pub fn path(&self) -> PathBuf {
        self.memory_dir.join(format!("{}.json", self.session_id))
    }

    pub fn load(memory_dir: &Path, session_id: &str) -> Result<Self> {
        let path = memory_dir.join(format!("{session_id}.json"));
        let text = fs::read_to_string(&path)
            .with_context(|| format!("cannot read session {}", path.display()))?;
        let mut session: Session = serde_json::from_str(&text)
            .with_context(|| format!("invalid session file {}", path.display()))?;
        session.memory_dir = memory_dir.to_path_buf();
        Ok(session)
    }

    pub fn add(&mut self, message: Message) {
        if let Some(usage) = &message.usage {
            self.usage.input_tokens += usage.input_tokens;
            self.usage.output_tokens += usage.output_tokens;
        }
        self.messages.push(message);
    }

    /// Write the session atomically, indented like Python's `json.dump(..., indent=4)`.
    pub fn save(&self) -> Result<()> {
        fs::create_dir_all(&self.memory_dir)
            .with_context(|| format!("cannot create {}", self.memory_dir.display()))?;
        let mut buf = Vec::new();
        let mut serializer =
            Serializer::with_formatter(&mut buf, PrettyFormatter::with_indent(b"    "));
        self.serialize(&mut serializer)?;
        let path = self.path();
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, &buf).with_context(|| format!("cannot write {}", tmp.display()))?;
        fs::rename(&tmp, &path).with_context(|| format!("cannot write {}", path.display()))?;
        Ok(())
    }

    /// `(session_id, title)` for every session file in the memory directory, sorted by ID.
    pub fn list(memory_dir: &Path) -> Result<Vec<(String, String)>> {
        let mut sessions = Vec::new();
        let entries = match fs::read_dir(memory_dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(sessions),
            Err(e) => {
                return Err(e).with_context(|| format!("cannot list {}", memory_dir.display()));
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(title) = fs::read_to_string(&path)
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|v| v.get("title").and_then(Value::as_str).map(str::to_string))
            else {
                continue;
            };
            if let Some(id) = path.file_stem().and_then(|s| s.to_str()) {
                sessions.push((id.to_string(), title));
            }
        }
        sessions.sort();
        Ok(sessions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_loads_and_lists() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = Session::new(dir.path());
        session.add(Message::user("hi"));
        session.add(Message::assistant(
            "hello",
            vec![],
            Some(Usage {
                input_tokens: 3,
                output_tokens: 2,
            }),
        ));
        session.save().unwrap();
        fs::write(dir.path().join("not-a-session.json"), "{}").unwrap();

        let loaded = Session::load(dir.path(), &session.session_id).unwrap();
        assert_eq!(loaded.messages, session.messages);
        assert_eq!(loaded.usage.input_tokens, 3);
        let listed = Session::list(dir.path()).unwrap();
        assert_eq!(
            listed,
            vec![(session.session_id.clone(), session.title.clone())]
        );
    }

    #[test]
    fn loads_python_session_files() {
        let dir = tempfile::tempdir().unwrap();
        let raw = r#"{
    "session_id": "abc",
    "title": "Untiled session ~abc",
    "messages": [
        {"content": "which model?", "role": "user"},
        {"content": "Nemotron", "role": "assistant", "tool_calls": null, "usage": null}
    ],
    "usage": {"input_tokens": 0, "output_tokens": 0}
}"#;
        fs::write(dir.path().join("abc.json"), raw).unwrap();
        let session = Session::load(dir.path(), "abc").unwrap();
        assert_eq!(session.messages.len(), 2);
        assert_eq!(session.messages[1].content.as_deref(), Some("Nemotron"));
    }
}
