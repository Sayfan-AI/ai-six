//! `ai6`: interactive command-line frontend for the Rust version of AI-6.

use std::env;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use ai_six::builder::memory_dir;
use ai_six::{Agent, BuildOptions, Config, Session, ToolCall, build_agent};
use anyhow::{Context, Result};
use clap::Parser;

#[derive(Parser)]
#[command(name = "ai6", version, about = "AI-6 agent (Rust version)")]
struct Args {
    /// Config file (JSON, YAML or TOML), in the same format as the Python version's configs
    #[arg(short, long, default_value = "config.json")]
    config: PathBuf,
    /// Resume a saved session by ID
    #[arg(short, long)]
    session: Option<String>,
    /// List saved sessions and exit
    #[arg(short, long)]
    list: bool,
    /// Working directory for tools (default: the current directory)
    #[arg(long)]
    cwd: Option<PathBuf>,
    /// Send one prompt, print the answer and exit
    #[arg(short, long)]
    prompt: Option<String>,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn one_line(text: &str, max_chars: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > max_chars {
        format!("{}…", flat.chars().take(max_chars).collect::<String>())
    } else {
        flat
    }
}

fn print_tool_call(agent: &str, call: &ToolCall, result: &str) {
    let who = if agent.is_empty() {
        String::new()
    } else {
        format!(":{agent}")
    };
    eprintln!(
        "\n[tool{who}] {} {} -> {}",
        call.name,
        one_line(&call.arguments, 160),
        one_line(result, 160)
    );
}

/// Send one message, streaming the answer to stdout and noting session summarization.
fn send(agent: &mut Agent, input: &str) -> Result<()> {
    let session_before = agent.session.session_id.clone();
    let mut on_chunk = |chunk: &str| {
        print!("{chunk}");
        let _ = io::stdout().flush();
    };
    let mut on_tool = |call: &ToolCall, result: &str| print_tool_call("", call, result);
    let result = agent.send(input, &mut on_chunk, &mut on_tool);
    println!();
    result?;
    if agent.session.session_id != session_before {
        eprintln!(
            "[session {session_before} was summarized; continuing in {}]",
            agent.session.session_id
        );
    }
    Ok(())
}

fn run() -> Result<()> {
    let args = Args::parse();
    let mut config = Config::from_file(&args.config)?;
    let config_dir = args
        .config
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_path_buf();

    if args.list {
        for (id, title) in Session::list(&memory_dir(&config, &config_dir))? {
            println!("{id}  {title}");
        }
        return Ok(());
    }

    let cwd = match args.cwd {
        Some(dir) => dir,
        None => env::current_dir()?,
    };
    let cwd = cwd
        .canonicalize()
        .with_context(|| format!("working directory {} not found", cwd.display()))?;
    if let Some(id) = &args.session {
        // Fail early on a mistyped ID instead of silently starting a new session
        Session::load(&memory_dir(&config, &config_dir), id)?;
        config.session_id = Some(id.clone());
    }

    let mut options = BuildOptions::new(&cwd, config_dir);
    options.observer = Some(Arc::new(print_tool_call));
    let built = build_agent(&config, &options)?;
    for warning in &built.warnings {
        eprintln!("Warning: {warning}");
    }
    let mut agent = built.agent;

    if let Some(prompt) = &args.prompt {
        send(&mut agent, prompt)?;
    } else {
        println!(
            "AI-6 (Rust) · model {} · tools: {} · cwd {}",
            agent.model(),
            agent.tool_names().join(", "),
            cwd.display()
        );
        let stdin = io::stdin();
        loop {
            print!("👤 [You]: ");
            io::stdout().flush()?;
            let mut line = String::new();
            if stdin.lock().read_line(&mut line)? == 0 {
                println!();
                break;
            }
            let input = line.trim();
            if input.is_empty() {
                continue;
            }
            if matches!(input, "exit" | "quit") {
                break;
            }
            print!("🤖 [AI-6]: ");
            io::stdout().flush()?;
            match send(&mut agent, input) {
                Ok(()) => println!("----------"),
                Err(e) => eprintln!("Error: {e:#}\n----------"),
            }
        }
    }
    agent.session.save()?;
    println!("Session saved with ID: {}", agent.session.session_id);
    Ok(())
}
