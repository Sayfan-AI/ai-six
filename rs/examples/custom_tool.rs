//! Give an agent your own tool by implementing the `Tool` trait.
//!
//!     cargo run --example custom_tool -- README.md
//!
//! Uses OPENAI_API_KEY, OPENAI_BASE_URL (default FreeAI) and AI6_MODEL (default auto/coding:free).

use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use ai_six::tool::str_arg;
use ai_six::{Agent, OpenAIProvider, Session, Tool};
use anyhow::{Context, Result};
use serde_json::{Value, json};

/// Counts lines, words and characters in a text file, and lists its most common words.
struct WordStats {
    cwd: PathBuf,
}

impl Tool for WordStats {
    fn name(&self) -> &str {
        "word_stats"
    }

    fn description(&self) -> String {
        "Count the lines, words and characters in a text file and list its 10 most common words \
         (ignoring words shorter than 4 letters)."
            .into()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {"path": {"type": "string", "description": "Path of the text file"}},
            "required": ["path"],
        })
    }

    fn run(&self, args: &Value) -> Result<String> {
        let path = self.cwd.join(str_arg(args, "path")?);
        let text =
            fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        let mut counts: HashMap<String, usize> = HashMap::new();
        for word in text.split(|c: char| !c.is_alphanumeric()) {
            if word.chars().count() >= 4 {
                *counts.entry(word.to_lowercase()).or_default() += 1;
            }
        }
        let mut common: Vec<(String, usize)> = counts.into_iter().collect();
        common.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        common.truncate(10);
        Ok(json!({
            "lines": text.lines().count(),
            "words": text.split_whitespace().count(),
            "characters": text.chars().count(),
            "most_common_words": common,
        })
        .to_string())
    }
}

fn main() -> Result<()> {
    let file = env::args().nth(1).unwrap_or_else(|| "README.md".into());
    let cwd = env::current_dir()?;
    if !Path::new(&file).is_file() {
        anyhow::bail!("{file} not found in {}", cwd.display());
    }

    let api_key = env::var("OPENAI_API_KEY").context("set OPENAI_API_KEY")?;
    let base_url =
        env::var("OPENAI_BASE_URL").unwrap_or_else(|_| "https://www.freeai.com/api/v1".into());
    let model = env::var("AI6_MODEL").unwrap_or_else(|_| "auto/coding:free".into());
    let provider = OpenAIProvider::new(api_key, Some(&base_url))?;

    // Only the custom tool: the agent has to use it to answer
    let tools: Vec<Box<dyn Tool>> = vec![Box::new(WordStats { cwd })];
    let session = Session::new(&env::temp_dir().join("ai6-examples"));
    let mut agent = Agent::new(Box::new(provider), model, tools, session, None);

    agent.send(
        &format!(
            "How long is {file}, and what do its most common words say about what it covers? \
             Answer in three short sentences."
        ),
        &mut |chunk| {
            print!("{chunk}");
            let _ = io::stdout().flush();
        },
        &mut |call, result| eprintln!("[{} {}] {result}\n", call.name, call.arguments),
    )?;
    println!();
    Ok(())
}
