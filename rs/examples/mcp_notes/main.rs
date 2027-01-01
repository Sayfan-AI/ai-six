//! Use tools from an MCP server. This starts `notes_server.py` (a stdlib-only MCP server in
//! this directory) over stdio and lets the agent call its add_note and list_notes tools.
//!
//!     cargo run --example mcp_notes
//!
//! Uses OPENAI_API_KEY, OPENAI_BASE_URL (default FreeAI) and AI6_MODEL (default auto/coding:free).
//! The same server can go in a config file under `mcp_servers`, or in a directory listed in
//! `mcp_tools_dirs`; remote servers go under `remote_mcp_servers` with a `url`.

use std::env;
use std::io::{self, Write};

use ai_six::{BuildOptions, Config, build_agent};
use anyhow::Result;
use serde_json::json;

fn main() -> Result<()> {
    let server = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/mcp_notes/notes_server.py"
    );
    let config = Config::from_value(json!({
        "default_model_id": env::var("AI6_MODEL").unwrap_or_else(|_| "auto/coding:free".into()),
        "memory_dir": env::temp_dir().join("ai6-examples"),
        "provider_config": {"openai": {
            "api_key": "${OPENAI_API_KEY}",
            "base_url": env::var("OPENAI_BASE_URL").unwrap_or_else(|_| "https://www.freeai.com/api/v1".into()),
        }},
        "mcp_servers": [{"name": "notes", "command": "python3", "args": [server]}],
        // Only the MCP server's tools, so the agent can't fall back to bash
        "enabled_tools": ["add_note", "list_notes"],
    }))?;

    let built = build_agent(&config, &BuildOptions::new(env::current_dir()?, "."))?;
    for warning in &built.warnings {
        eprintln!("Warning: {warning}");
    }
    let mut agent = built.agent;
    println!("Tools: {}\n", agent.tool_names().join(", "));

    agent.send(
        "Add two notes, \"buy milk\" and \"ship the Rust port of AI-6\", then list all notes.",
        &mut |chunk| {
            print!("{chunk}");
            let _ = io::stdout().flush();
        },
        &mut |call, result| eprintln!("[{} {}] {result}", call.name, call.arguments),
    )?;
    println!();
    Ok(())
}
