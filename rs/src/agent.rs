//! The agent loop: send the conversation to the model, run any requested tools, feed the
//! results back, and repeat until the model answers without tool calls.

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

use crate::message::{Message, Role, ToolCall};
use crate::model_info::{DEFAULT_CONTEXT_WINDOW, context_window_size};
use crate::provider::LlmProvider;
use crate::session::Session;
use crate::tool::{Tool, str_arg};
use crate::tools::truncate_middle;

pub const DEFAULT_MAX_STEPS: usize = 50;
pub const DEFAULT_SUMMARY_THRESHOLD_RATIO: f64 = 0.8;

const SUMMARY_PROMPT: &str = "You are a helpful assistant tasked with summarizing a conversation. \
    Create a concise summary that captures the key points, questions, decisions, and context \
    from the session. The summary should be informative enough that someone \
    reading it would understand what was discussed, what conclusions were reached, \
    and what important context should be carried forward. \
    Focus on preserving information that will be useful for continuing the conversation, \
    including names, technical terms, important numbers, and specific details that might \
    be referenced later. Avoid unnecessary details, repetitive information, or tangential discussions.";

/// Longest tool result kept in the transcript sent for summarization.
const SUMMARY_TOOL_RESULT_BYTES: usize = 2_000;

/// Session tools every agent has, as in the Python version.
const MEMORY_TOOLS: &[&str] = &[
    "list_sessions",
    "load_session",
    "get_session_id",
    "delete_session",
];

pub struct Agent {
    /// Empty for the top-level agent; sub-agents are named in the config.
    pub name: String,
    provider: Box<dyn LlmProvider>,
    model: String,
    tools: Vec<Box<dyn Tool>>,
    pub session: Session,
    system_prompt: Option<String>,
    /// Maximum model calls per user message, to stop runaway tool loops.
    pub max_steps: usize,
    pub context_window: u64,
    pub summary_threshold_ratio: f64,
    /// Tokens used by the latest model call (prompt plus completion), as reported by the API.
    last_context_tokens: Option<u64>,
    /// A session requested by load_session, switched to once the current message is answered.
    pending_session: Option<Session>,
    /// The built-in session tools this agent offers (all of MEMORY_TOOLS unless filtered).
    memory_tools: Vec<&'static str>,
}

impl Agent {
    /// Create an agent. If the session is new and a system prompt is given, it's added first.
    pub fn new(
        provider: Box<dyn LlmProvider>,
        model: impl Into<String>,
        tools: Vec<Box<dyn Tool>>,
        mut session: Session,
        system_prompt: Option<String>,
    ) -> Self {
        let model = model.into();
        let system_prompt = system_prompt.filter(|p| !p.trim().is_empty());
        if session.messages.is_empty() {
            if let Some(prompt) = &system_prompt {
                session.add(Message::system(prompt.clone()));
            }
        }
        Agent {
            name: String::new(),
            provider,
            context_window: context_window_size(&model).unwrap_or(DEFAULT_CONTEXT_WINDOW),
            model,
            tools,
            session,
            system_prompt,
            max_steps: DEFAULT_MAX_STEPS,
            summary_threshold_ratio: DEFAULT_SUMMARY_THRESHOLD_RATIO,
            last_context_tokens: None,
            pending_session: None,
            memory_tools: MEMORY_TOOLS.to_vec(),
        }
    }

    /// Keep only the built-in session tools for which `keep` returns true
    /// (the builder applies `enabled_tools`/`disabled_tools` this way).
    pub fn retain_memory_tools(&mut self, keep: impl Fn(&str) -> bool) {
        self.memory_tools.retain(|name| keep(name));
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn tool_names(&self) -> Vec<&str> {
        self.tools
            .iter()
            .map(|t| t.name())
            .chain(self.memory_tools.iter().copied())
            .collect()
    }

    fn tool_specs(&self) -> Vec<Value> {
        let mut specs: Vec<Value> = self.tools.iter().map(|t| t.spec()).collect();
        let session_id_param = json!({
            "type": "object",
            "properties": {"session_id": {"type": "string", "description": "ID of the session"}},
            "required": ["session_id"],
        });
        let no_params = json!({"type": "object", "properties": {}});
        for (name, description, parameters) in [
            (
                "list_sessions",
                "List all available sessions in memory.",
                &no_params,
            ),
            (
                "load_session",
                "Load a specific session by ID. It replaces the current conversation after this reply.",
                &session_id_param,
            ),
            (
                "get_session_id",
                "Get the ID of the current session.",
                &no_params,
            ),
            (
                "delete_session",
                "Delete a specific session by ID. The current session can't be deleted.",
                &session_id_param,
            ),
        ] {
            if !self.memory_tools.contains(&name) {
                continue;
            }
            specs.push(json!({"type": "function", "function": {
                "name": name, "description": description, "parameters": parameters}}));
        }
        specs
    }

    fn run_memory_tool(&mut self, name: &str, args: &Value) -> Result<String> {
        let memory_dir = self.session.memory_dir.clone();
        match name {
            "list_sessions" => {
                let sessions = Session::list(&memory_dir)?;
                if sessions.is_empty() {
                    return Ok("No sessions found in memory.".into());
                }
                let mut listing = Map::new();
                for (id, title) in sessions {
                    let filename = memory_dir.join(format!("{id}.json"));
                    listing.insert(id, json!({"title": title, "filename": filename}));
                }
                Ok(format!("Available sessions:\n{}", Value::Object(listing)))
            }
            "get_session_id" => Ok(self.session.session_id.clone()),
            "load_session" => {
                let id = str_arg(args, "session_id")?;
                match Session::load(&memory_dir, id) {
                    Ok(session) => {
                        self.pending_session = Some(session);
                        Ok(format!(
                            "Successfully loaded session: {id}. It becomes the current conversation after this reply."
                        ))
                    }
                    Err(_) => Ok(format!(
                        "Failed to load session: {id}. Session may not exist."
                    )),
                }
            }
            "delete_session" => {
                let id = str_arg(args, "session_id")?;
                if id == self.session.session_id {
                    bail!("cannot delete the current session");
                }
                let path = memory_dir.join(format!("{id}.json"));
                if !path.is_file() {
                    bail!("session {id} not found");
                }
                fs::remove_file(&path)
                    .with_context(|| format!("cannot delete {}", path.display()))?;
                Ok(format!("Deleted session: {id}"))
            }
            _ => unreachable!("not a memory tool: {name}"),
        }
    }

    /// Run a tool call. Failures become the tool result so the model can see and recover.
    pub fn execute(&mut self, call: &ToolCall) -> String {
        let args: Value = if call.arguments.trim().is_empty() {
            json!({})
        } else {
            match serde_json::from_str(&call.arguments) {
                Ok(args) => args,
                Err(e) => return format!("Error: invalid JSON arguments for {}: {e}", call.name),
            }
        };
        let result = if self.memory_tools.contains(&call.name.as_str()) {
            self.run_memory_tool(&call.name, &args)
        } else {
            match self.tools.iter().find(|t| t.name() == call.name) {
                Some(tool) => tool.run(&args),
                None => return format!("Error: unknown tool '{}'", call.name),
            }
        };
        match result {
            Ok(output) => output,
            Err(e) => format!("Error: {e:#}"),
        }
    }

    /// Send a user message and return the final answer. The session is saved after every step.
    /// If the conversation gets close to the context window, it's summarized into a new
    /// session afterwards (compare `session.session_id` before and after to notice).
    pub fn send(
        &mut self,
        input: &str,
        on_chunk: &mut dyn FnMut(&str),
        on_tool: &mut dyn FnMut(&ToolCall, &str),
    ) -> Result<String> {
        self.session.add(Message::user(input));
        let specs = self.tool_specs();
        for _ in 0..self.max_steps {
            let reply =
                match self
                    .provider
                    .stream(&self.session.messages, &specs, &self.model, on_chunk)
                {
                    Ok(reply) => reply,
                    Err(e) => {
                        let _ = self.session.save();
                        return Err(e);
                    }
                };
            self.last_context_tokens = reply
                .usage
                .as_ref()
                .map(|u| u.input_tokens + u.output_tokens);
            let calls = reply.tool_calls.clone().unwrap_or_default();
            let content = reply.content.clone().unwrap_or_default();
            self.session.add(reply);
            if calls.is_empty() {
                self.session.save()?;
                self.finish_turn()?;
                return Ok(content);
            }
            for call in &calls {
                let result = self.execute(call);
                on_tool(call, &result);
                self.session
                    .add(Message::tool(result, &call.name, &call.id));
            }
            self.session.save()?;
        }
        bail!(
            "stopped after {} model calls without a final answer",
            self.max_steps
        )
    }

    fn finish_turn(&mut self) -> Result<()> {
        if let Some(session) = self.pending_session.take() {
            self.session = session;
            self.last_context_tokens = None;
            return Ok(());
        }
        if self.context_tokens() as f64 >= self.summary_threshold_ratio * self.context_window as f64
        {
            self.summarize_and_reset()?;
        }
        Ok(())
    }

    /// Tokens in the current context: as reported for the latest call, else estimated at
    /// about 4 bytes per token.
    pub fn context_tokens(&self) -> u64 {
        self.last_context_tokens.unwrap_or_else(|| {
            let bytes: usize = self
                .session
                .messages
                .iter()
                .map(|m| m.content.as_deref().map_or(0, str::len))
                .sum();
            (bytes / 4) as u64
        })
    }

    /// Summarize the session, keep the full record in `<id>_detailed_log.json`, and continue
    /// in a new session that starts with the system prompt and the summary.
    pub fn summarize_and_reset(&mut self) -> Result<()> {
        self.session.save()?;
        let request = [
            Message::system(SUMMARY_PROMPT),
            Message::user(format!(
                "Please summarize the following session:\n\n{}",
                format_transcript(&self.session.messages)
            )),
        ];
        let summary = self
            .provider
            .stream(&request, &[], &self.model, &mut |_| {})
            .context("summarizing the session")?
            .content
            .unwrap_or_default()
            .trim()
            .to_string();

        let old_id = self.session.session_id.clone();
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or_default();
        let log = json!({
            "session_id": old_id,
            "messages": self.session.messages,
            "summary": summary,
            "token_count": self.session.usage.input_tokens + self.session.usage.output_tokens,
            "timestamp": timestamp.to_string(),
            "context_window_size": self.context_window,
        });
        let log_path = self
            .session
            .memory_dir
            .join(format!("{old_id}_detailed_log.json"));
        fs::write(&log_path, serde_json::to_string_pretty(&log)?)
            .with_context(|| format!("cannot write {}", log_path.display()))?;

        let mut session = Session::new(&self.session.memory_dir);
        if let Some(prompt) = &self.system_prompt {
            session.add(Message::system(prompt.clone()));
        }
        session.add(Message::system(format!(
            "Summary of previous conversation (session {old_id}):\n\n{summary}"
        )));
        session.save()?;
        self.session = session;
        self.last_context_tokens = None;
        Ok(())
    }
}

fn format_transcript(messages: &[Message]) -> String {
    messages
        .iter()
        .map(|m| {
            let content = m.content.as_deref().unwrap_or_default();
            match m.role {
                Role::Tool => format!(
                    "Tool ({}): {}",
                    m.name.as_deref().unwrap_or("unknown tool"),
                    truncate_middle(content.as_bytes(), SUMMARY_TOOL_RESULT_BYTES)
                ),
                Role::System => format!("System: {content}"),
                Role::User => format!("User: {content}"),
                Role::Assistant => {
                    let calls = m
                        .tool_calls
                        .iter()
                        .flatten()
                        .map(|c| format!("{}({})", c.name, c.arguments))
                        .collect::<Vec<_>>();
                    if calls.is_empty() {
                        format!("Assistant: {content}")
                    } else {
                        format!("Assistant: {content} [called {}]", calls.join(", "))
                    }
                }
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::Usage;
    use crate::tools::builtin_tools;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    /// Replays scripted assistant messages and records the conversations it was sent.
    #[derive(Clone, Default)]
    struct Scripted {
        replies: Arc<Mutex<VecDeque<Message>>>,
        requests: Arc<Mutex<Vec<Vec<Message>>>>,
    }

    impl Scripted {
        fn new(replies: Vec<Message>) -> Self {
            Scripted {
                replies: Arc::new(Mutex::new(replies.into())),
                ..Default::default()
            }
        }
    }

    impl LlmProvider for Scripted {
        fn stream(
            &self,
            messages: &[Message],
            _tools: &[Value],
            _model: &str,
            on_chunk: &mut dyn FnMut(&str),
        ) -> Result<Message> {
            self.requests.lock().unwrap().push(messages.to_vec());
            let reply = self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .expect("scripted reply");
            if let Some(text) = &reply.content {
                on_chunk(text);
            }
            Ok(reply)
        }
    }

    fn call(id: &str, name: &str, arguments: Value) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: arguments.to_string(),
            required: vec![],
        }
    }

    fn agent(dir: &std::path::Path, provider: Scripted) -> Agent {
        Agent::new(
            Box::new(provider),
            "m",
            builtin_tools(dir),
            Session::new(&dir.join("memory")),
            None,
        )
    }

    #[test]
    fn runs_tools_until_final_answer() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("a.txt"), "hello world\n").unwrap();
        let provider = Scripted::new(vec![
            Message::assistant(
                "",
                vec![
                    call(
                        "c1",
                        "edit_file",
                        json!({"path": "a.txt", "old_string": "world", "new_string": "AI-6"}),
                    ),
                    call("c2", "bash", json!({"command": "cat a.txt"})),
                ],
                None,
            ),
            Message::assistant("", vec![call("c3", "nope", json!({}))], None),
            Message::assistant("Done.", vec![], None),
        ]);
        let mut agent = Agent::new(
            Box::new(provider),
            "m",
            builtin_tools(&work),
            Session::new(&dir.path().join("memory")),
            Some("Be brief.".into()),
        );

        let mut text = String::new();
        let mut tool_results = Vec::new();
        let answer = agent
            .send("fix it", &mut |c| text.push_str(c), &mut |call, result| {
                tool_results.push((call.name.clone(), result.to_string()))
            })
            .unwrap();

        assert_eq!(answer, "Done.");
        assert_eq!(text, "Done.");
        assert_eq!(
            tool_results[0].1,
            format!("Replaced 1 occurrence in {}", work.join("a.txt").display())
        );
        assert_eq!(tool_results[1].1, "hello AI-6\n[exit code: 0]");
        assert_eq!(tool_results[2].1, "Error: unknown tool 'nope'");
        let roles: Vec<Role> = agent.session.messages.iter().map(|m| m.role).collect();
        use Role::*;
        assert_eq!(
            roles,
            vec![
                System, User, Assistant, Tool, Tool, Assistant, Tool, Assistant
            ]
        );

        let saved = Session::load(&dir.path().join("memory"), &agent.session.session_id).unwrap();
        assert_eq!(saved.messages, agent.session.messages);
    }

    #[test]
    fn stops_runaway_tool_loops() {
        let dir = tempfile::tempdir().unwrap();
        let replies = (0..3)
            .map(|i| {
                Message::assistant(
                    "",
                    vec![call(&format!("c{i}"), "bash", json!({"command": "true"}))],
                    None,
                )
            })
            .collect();
        let mut agent = agent(dir.path(), Scripted::new(replies));
        agent.max_steps = 3;
        let err = agent.send("loop", &mut |_| {}, &mut |_, _| {}).unwrap_err();
        assert!(err.to_string().contains("stopped after 3"));
    }

    #[test]
    fn memory_tools_manage_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let memory = dir.path().join("memory");
        let mut old = Session::new(&memory);
        old.add(Message::user("old question"));
        old.save().unwrap();
        let mut doomed = Session::new(&memory);
        doomed.add(Message::user("delete me"));
        doomed.save().unwrap();

        let provider = Scripted::new(vec![
            Message::assistant(
                "",
                vec![
                    call("c1", "get_session_id", json!({})),
                    call("c2", "list_sessions", json!({})),
                    call(
                        "c3",
                        "delete_session",
                        json!({"session_id": doomed.session_id}),
                    ),
                    call("c4", "load_session", json!({"session_id": old.session_id})),
                ],
                None,
            ),
            Message::assistant("Switched.", vec![], None),
        ]);
        let mut agent = agent(dir.path(), provider);
        let current_id = agent.session.session_id.clone();
        let mut results = Vec::new();
        agent
            .send("switch", &mut |_| {}, &mut |_, r| {
                results.push(r.to_string())
            })
            .unwrap();

        assert_eq!(results[0], current_id);
        assert!(results[1].starts_with("Available sessions:"));
        assert!(results[1].contains(&old.session_id));
        assert_eq!(
            results[2],
            format!("Deleted session: {}", doomed.session_id)
        );
        assert!(results[3].starts_with("Successfully loaded session"));
        assert!(!memory.join(format!("{}.json", doomed.session_id)).exists());
        // The switch happens after the reply, and the finished conversation is kept
        assert_eq!(agent.session.session_id, old.session_id);
        let finished = Session::load(&memory, &current_id).unwrap();
        assert_eq!(
            finished.messages.last().unwrap().content.as_deref(),
            Some("Switched.")
        );
    }

    #[test]
    fn summarizes_near_the_context_limit() {
        let dir = tempfile::tempdir().unwrap();
        let usage = Some(Usage {
            input_tokens: 900,
            output_tokens: 50,
        });
        let provider = Scripted::new(vec![
            Message::assistant("Here's a long answer.", vec![], usage),
            Message::assistant("They discussed a long answer.", vec![], None),
            Message::assistant("Next.", vec![], None),
        ]);
        let requests = provider.requests.clone();
        let mut agent = Agent::new(
            Box::new(provider),
            "m",
            vec![],
            Session::new(&dir.path().join("memory")),
            Some("Be brief.".into()),
        );
        agent.context_window = 1_000;
        let old_id = agent.session.session_id.clone();

        agent.send("question", &mut |_| {}, &mut |_, _| {}).unwrap();
        assert_ne!(agent.session.session_id, old_id);
        let contents: Vec<&str> = agent
            .session
            .messages
            .iter()
            .map(|m| m.content.as_deref().unwrap())
            .collect();
        assert_eq!(contents[0], "Be brief.");
        assert!(contents[1].contains("They discussed a long answer."));
        assert!(contents[1].contains(&old_id));
        let summary_request = requests.lock().unwrap()[1].clone();
        assert!(
            summary_request[1]
                .content
                .as_deref()
                .unwrap()
                .contains("User: question")
        );
        assert!(
            dir.path()
                .join(format!("memory/{old_id}_detailed_log.json"))
                .exists()
        );

        // Below the threshold nothing changes
        let new_id = agent.session.session_id.clone();
        agent.send("more", &mut |_| {}, &mut |_, _| {}).unwrap();
        assert_eq!(agent.session.session_id, new_id);
    }
}
