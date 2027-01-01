//! The agent loop: send the conversation to the model, run any requested tools, feed the
//! results back, and repeat until the model answers without tool calls.

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::message::{Message, ToolCall};
use crate::provider::LlmProvider;
use crate::session::Session;
use crate::tool::Tool;

pub const DEFAULT_MAX_STEPS: usize = 50;

pub struct Agent {
    provider: Box<dyn LlmProvider>,
    model: String,
    tools: Vec<Box<dyn Tool>>,
    pub session: Session,
    /// Maximum model calls per user message, to stop runaway tool loops.
    pub max_steps: usize,
}

impl Agent {
    pub fn new(
        provider: Box<dyn LlmProvider>,
        model: impl Into<String>,
        tools: Vec<Box<dyn Tool>>,
        session: Session,
    ) -> Self {
        Agent {
            provider,
            model: model.into(),
            tools,
            session,
            max_steps: DEFAULT_MAX_STEPS,
        }
    }

    pub fn tool_names(&self) -> Vec<&str> {
        self.tools.iter().map(|t| t.name()).collect()
    }

    /// Run a tool call. Failures become the tool result so the model can see and recover.
    pub fn execute(&self, call: &ToolCall) -> String {
        let Some(tool) = self.tools.iter().find(|t| t.name() == call.name) else {
            return format!("Error: unknown tool '{}'", call.name);
        };
        let args: Value = if call.arguments.trim().is_empty() {
            json!({})
        } else {
            match serde_json::from_str(&call.arguments) {
                Ok(args) => args,
                Err(e) => return format!("Error: invalid JSON arguments for {}: {e}", call.name),
            }
        };
        match tool.run(&args) {
            Ok(output) => output,
            Err(e) => format!("Error: {e:#}"),
        }
    }

    /// Send a user message and return the final answer. The session is saved after every step.
    pub fn send(
        &mut self,
        input: &str,
        on_chunk: &mut dyn FnMut(&str),
        on_tool: &mut dyn FnMut(&ToolCall, &str),
    ) -> Result<String> {
        self.session.add(Message::user(input));
        let specs: Vec<Value> = self.tools.iter().map(|t| t.spec()).collect();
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
            let calls = reply.tool_calls.clone().unwrap_or_default();
            let content = reply.content.clone().unwrap_or_default();
            self.session.add(reply);
            if calls.is_empty() {
                self.session.save()?;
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::Role;
    use crate::tools::builtin_tools;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    /// Replays scripted assistant messages and records what it was sent.
    struct Scripted {
        replies: RefCell<VecDeque<Message>>,
        seen: RefCell<Vec<usize>>,
    }

    impl LlmProvider for Scripted {
        fn stream(
            &self,
            messages: &[Message],
            tools: &[Value],
            _model: &str,
            on_chunk: &mut dyn FnMut(&str),
        ) -> Result<Message> {
            assert_eq!(tools.len(), 4);
            self.seen.borrow_mut().push(messages.len());
            let reply = self
                .replies
                .borrow_mut()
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

    #[test]
    fn runs_tools_until_final_answer() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir(&work).unwrap();
        std::fs::write(work.join("a.txt"), "hello world\n").unwrap();
        let replies = VecDeque::from([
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
        let provider = Scripted {
            replies: RefCell::new(replies),
            seen: RefCell::default(),
        };
        let session = Session::new(&dir.path().join("memory"));
        let mut agent = Agent::new(Box::new(provider), "m", builtin_tools(&work), session);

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
            vec![User, Assistant, Tool, Tool, Assistant, Tool, Assistant]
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
        let provider = Scripted {
            replies: RefCell::new(replies),
            seen: RefCell::default(),
        };
        let mut agent = Agent::new(
            Box::new(provider),
            "m",
            builtin_tools(dir.path()),
            Session::new(dir.path()),
        );
        agent.max_steps = 3;
        let err = agent.send("loop", &mut |_| {}, &mut |_, _| {}).unwrap_err();
        assert!(err.to_string().contains("stopped after 3"));
    }
}
