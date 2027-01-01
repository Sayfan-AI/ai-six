//! The smallest AI-6 program: an agent with the built-in tools, configured in code.
//!
//!     cargo run --example hello_agent -- "What is this project about?"
//!
//! Uses OPENAI_API_KEY, OPENAI_BASE_URL (default FreeAI) and AI6_MODEL (default auto/coding:free).

use std::env;
use std::io::{self, Write};

use ai_six::tools::builtin_tools;
use ai_six::{Agent, OpenAIProvider, Session};
use anyhow::{Context, Result};

fn main() -> Result<()> {
    let prompt = env::args().skip(1).collect::<Vec<_>>().join(" ");
    let prompt = if prompt.is_empty() {
        "List the files in the current directory and describe this project in two sentences."
            .to_string()
    } else {
        prompt
    };

    let api_key = env::var("OPENAI_API_KEY").context("set OPENAI_API_KEY")?;
    let base_url =
        env::var("OPENAI_BASE_URL").unwrap_or_else(|_| "https://www.freeai.com/api/v1".into());
    let model = env::var("AI6_MODEL").unwrap_or_else(|_| "auto/coding:free".into());
    let provider = OpenAIProvider::new(api_key, Some(&base_url))?;

    // Tools work in the current directory; sessions are saved under the temp directory
    let cwd = env::current_dir()?;
    let session = Session::new(&env::temp_dir().join("ai6-examples"));
    let mut agent = Agent::new(
        Box::new(provider),
        model,
        builtin_tools(&cwd),
        session,
        Some(
            "You are a concise assistant. Use the tools to look things up instead of guessing."
                .into(),
        ),
    );

    agent.send(
        &prompt,
        &mut |chunk| {
            print!("{chunk}");
            let _ = io::stdout().flush();
        },
        &mut |call, result| {
            let first_line = result.lines().next().unwrap_or_default();
            eprintln!("\n[{}] {first_line}", call.name);
        },
    )?;
    println!();
    Ok(())
}
