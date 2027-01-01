//! Use another agent over A2A (Agent2Agent). This starts `echo_agent.py` (a stdlib-only A2A
//! agent in this directory); each skill in its agent card becomes a tool, here `echo_Echo_Text`.
//!
//!     cargo run --example a2a_echo
//!
//! Uses OPENAI_API_KEY, OPENAI_BASE_URL (default FreeAI) and AI6_MODEL (default auto/coding:free).
//! In a config file, A2A agents go under `a2a_servers` with a `name` and `url`.

use std::env;
use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};

use ai_six::{BuildOptions, Config, build_agent};
use anyhow::{Context, Result};
use serde_json::json;

/// Kills the echo agent when the example exits.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn main() -> Result<()> {
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/a2a_echo/echo_agent.py"
    );
    let mut server = Server(
        Command::new("python3")
            .arg(script)
            .stdout(Stdio::piped())
            .spawn()
            .context("cannot start echo_agent.py with python3")?,
    );
    let mut line = String::new();
    BufReader::new(server.0.stdout.take().expect("piped stdout")).read_line(&mut line)?;
    let port = line
        .trim()
        .strip_prefix("listening on ")
        .context("echo agent didn't report its port")?;

    let config = Config::from_value(json!({
        "default_model_id": env::var("AI6_MODEL").unwrap_or_else(|_| "auto/coding:free".into()),
        "memory_dir": env::temp_dir().join("ai6-examples"),
        "provider_config": {"openai": {
            "api_key": "${OPENAI_API_KEY}",
            "base_url": env::var("OPENAI_BASE_URL").unwrap_or_else(|_| "https://www.freeai.com/api/v1".into()),
        }},
        "a2a_servers": [{"name": "echo", "url": format!("http://127.0.0.1:{port}")}],
        "enabled_tools": ["echo_Echo_Text", "a2a_task_status", "a2a_task_cancel"],
    }))?;
    let built = build_agent(&config, &BuildOptions::new(env::current_dir()?, "."))?;
    for warning in &built.warnings {
        eprintln!("Warning: {warning}");
    }
    let mut agent = built.agent;
    println!("Tools: {}\n", agent.tool_names().join(", "));

    agent.send(
        "Use the echo agent twice: first echo \"hello from AI-6\", then echo \"slow and steady\" \
         (that one starts a longer task). Report exactly what the agent returned each time.",
        &mut |chunk| {
            print!("{chunk}");
            let _ = io::stdout().flush();
        },
        &mut |call, result| {
            eprintln!(
                "[{} {}] {}",
                call.name,
                call.arguments,
                result.replace('\n', " | ")
            )
        },
    )?;
    println!();
    Ok(())
}
