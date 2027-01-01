//! Rust CLI program builder: the Rust counterpart of py/examples/cli-program-builder. A project
//! manager agent coordinates a developer and a tester sub-agent to build a Rust CLI program.
//!
//!     cargo run --example cli_program_builder -- [--output-dir DIR] ["program description"]
//!
//! Without a description it asks interactively. Projects go in --output-dir (default
//! $CLI_PROGRAM_BUILDER_OUTPUT_DIR or ~/rust-cli-projects). Needs cargo and OPENAI_API_KEY.

use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ai_six::{Agent, BuildOptions, Config, build_agent};
use anyhow::{Context, Result};

fn output_dir(args: &mut Vec<String>) -> PathBuf {
    let from_flag = args.iter().position(|a| a == "--output-dir").map(|i| {
        let dir = args.get(i + 1).cloned().unwrap_or_default();
        args.drain(i..(i + 2).min(args.len()));
        dir
    });
    let dir = from_flag
        .or_else(|| env::var("CLI_PROGRAM_BUILDER_OUTPUT_DIR").ok())
        .unwrap_or_else(|| "~/rust-cli-projects".into());
    match dir.strip_prefix("~/") {
        Some(rest) => PathBuf::from(env::var("HOME").unwrap_or_default()).join(rest),
        None => PathBuf::from(dir),
    }
}

fn build(agent: &mut Agent, request: &str) -> Result<()> {
    agent.send(
        request,
        &mut |chunk| {
            print!("{chunk}");
            let _ = io::stdout().flush();
        },
        &mut |call, _| {
            eprintln!(
                "[project-manager] {} {}",
                call.name,
                one_line(&call.arguments)
            )
        },
    )?;
    println!();
    Ok(())
}

fn one_line(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(120) {
        Some((i, _)) => format!("{}…", &flat[..i]),
        None => flat,
    }
}

fn main() -> Result<()> {
    let mut args: Vec<String> = env::args().skip(1).collect();
    let output_dir = output_dir(&mut args);
    fs::create_dir_all(&output_dir)
        .with_context(|| format!("cannot create {}", output_dir.display()))?;
    let output_dir = output_dir.canonicalize()?;
    println!("Projects will be created in: {}", output_dir.display());

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/cli_program_builder");
    let mut config = Config::from_file(&dir.join("config.yaml"))?;
    let note = format!(
        "\n\nIMPORTANT: Create all projects in the output directory: {}",
        output_dir.display()
    );
    config.system_prompt = config.system_prompt.map(|p| p + &note);
    for agent in &mut config.agents {
        agent.system_prompt = agent.system_prompt.take().map(|p| p + &note);
    }

    // Tools run in the output directory; show what the sub-agents do as they work
    let mut options = BuildOptions::new(&output_dir, &dir);
    options.observer = Some(Arc::new(|agent, call, _| {
        eprintln!("  [{agent}] {} {}", call.name, one_line(&call.arguments))
    }));
    let built = build_agent(&config, &options)?;
    for warning in &built.warnings {
        eprintln!("Warning: {warning}");
    }
    let mut agent = built.agent;

    let request = args.join(" ");
    if !request.trim().is_empty() {
        build(&mut agent, &request)?;
    } else {
        println!(
            "\nHello! I'm a project manager for Rust CLI programs. I work with a developer and a \
             tester sub-agent.\nWhat Rust CLI program would you like to build?\n"
        );
        let stdin = io::stdin();
        loop {
            print!("Describe your CLI program or a change (or 'quit' to exit): ");
            io::stdout().flush()?;
            let mut line = String::new();
            if stdin.lock().read_line(&mut line)? == 0 {
                break;
            }
            let input = line.trim();
            if matches!(input.to_lowercase().as_str(), "quit" | "exit" | "q") {
                break;
            }
            if !input.is_empty() {
                build(&mut agent, input)?;
            }
        }
    }
    println!("Session saved with ID: {}", agent.session.session_id);
    Ok(())
}
