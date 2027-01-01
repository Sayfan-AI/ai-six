//! GitHub user analyzer: a port of py/examples/github-analyzer. The agent gathers data with the
//! gh CLI through the bash tool and writes a report, then answers follow-up questions.
//!
//!     cargo run --example github_analyzer -- <github_username>
//!
//! Needs an authenticated gh CLI (`gh auth login`) and OPENAI_API_KEY; see config.yaml.

use std::env;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;
use std::sync::Arc;

use ai_six::{Agent, BuildOptions, Config, build_agent};
use anyhow::{Result, bail};

fn ask(agent: &mut Agent, message: &str) -> Result<()> {
    agent.send(
        message,
        &mut |chunk| {
            print!("{chunk}");
            let _ = io::stdout().flush();
        },
        &mut |call, _| eprintln!("[{}] {}", call.name, call.arguments),
    )?;
    println!();
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [username] = args.as_slice() else {
        bail!("usage: cargo run --example github_analyzer -- <github_username>");
    };

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/github_analyzer");
    let mut config = Config::from_file(&dir.join("config.yaml"))?;
    config.system_prompt = config
        .system_prompt
        .map(|prompt| prompt.replace("{username}", username));

    let mut options = BuildOptions::new(env::current_dir()?, &dir);
    options.observer = Some(Arc::new(|_, call, _| {
        eprintln!("[{}] {}", call.name, call.arguments)
    }));
    let mut agent = build_agent(&config, &options)?.agent;

    let title = format!("Starting GitHub analysis for user: {username}");
    println!("{title}\n{}", "=".repeat(title.len()));
    ask(
        &mut agent,
        &format!(
            "Analyze the GitHub user '{username}' and provide a comprehensive activity report."
        ),
    )?;

    // Follow-up questions when run interactively
    if io::stdin().is_terminal() {
        let stdin = io::stdin();
        loop {
            print!("\nAsk a follow-up question (or 'quit' to exit): ");
            io::stdout().flush()?;
            let mut line = String::new();
            if stdin.lock().read_line(&mut line)? == 0 {
                break;
            }
            let question = line.trim();
            if matches!(question.to_lowercase().as_str(), "quit" | "exit" | "q") {
                break;
            }
            if !question.is_empty() {
                ask(&mut agent, question)?;
            }
        }
    }
    println!("Session saved with ID: {}", agent.session.session_id);
    Ok(())
}
