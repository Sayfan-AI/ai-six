//! `ai6`: interactive command-line frontend for the Rust version of AI-6.

use std::env;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ai_six::tools::builtin_tools;
use ai_six::{Agent, Config, Message, OpenAIProvider, Session, ToolCall};
use anyhow::{Context, Result};
use clap::Parser;

#[derive(Parser)]
#[command(name = "ai6", version, about = "AI-6 agent (Rust version)")]
struct Args {
    /// Config file, in the same JSON format as the Python CLI's config.json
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

/// Relative memory directories are resolved against the config file's directory.
fn memory_dir(config: &Config, config_path: &Path) -> PathBuf {
    let base = config_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    match config.memory_dir.as_deref().filter(|d| !d.is_empty()) {
        Some(dir) if Path::new(dir).is_absolute() => PathBuf::from(dir),
        Some(dir) => base.join(dir),
        None => base.join("memory"),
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

fn run() -> Result<()> {
    let args = Args::parse();
    let config = Config::from_file(&args.config)?;
    let memory_dir = memory_dir(&config, &args.config);

    if args.list {
        for (id, title) in Session::list(&memory_dir)? {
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

    let session = match &args.session {
        Some(id) => Session::load(&memory_dir, id)?,
        None => {
            let mut session = Session::new(&memory_dir);
            if let Some(prompt) = config.system_prompt.as_deref().filter(|p| !p.is_empty()) {
                session.add(Message::system(prompt));
            }
            session
        }
    };

    let openai = config.openai()?;
    let provider = OpenAIProvider::new(openai.api_key, openai.base_url.as_deref())?;
    let tools = builtin_tools(&cwd)
        .into_iter()
        .filter(|t| config.tool_enabled(t.name()))
        .collect();
    let mut agent = Agent::new(Box::new(provider), &config.default_model_id, tools, session);

    let mut on_chunk = |chunk: &str| {
        print!("{chunk}");
        let _ = io::stdout().flush();
    };
    let mut on_tool = |call: &ToolCall, result: &str| {
        eprintln!(
            "\n[tool] {} {} -> {}",
            call.name,
            one_line(&call.arguments, 160),
            one_line(result, 160)
        );
    };

    if let Some(prompt) = &args.prompt {
        let result = agent.send(prompt, &mut on_chunk, &mut on_tool);
        println!();
        result?;
    } else {
        println!(
            "AI-6 (Rust) · model {} · tools: {} · cwd {}",
            config.default_model_id,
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
            match agent.send(input, &mut on_chunk, &mut on_tool) {
                Ok(_) => println!("\n----------"),
                Err(e) => eprintln!("\nError: {e:#}\n----------"),
            }
        }
    }
    agent.session.save()?;
    println!("Session saved with ID: {}", agent.session.session_id);
    Ok(())
}
