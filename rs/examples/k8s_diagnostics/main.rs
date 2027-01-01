//! Diagnose a Kubernetes cluster through the k8s-ai A2A agent: the Rust counterpart of
//! py/examples/a2a-test. It registers the cluster with k8s-ai's admin API using a read-only
//! kubeconfig, then asks an AI-6 agent that can only use k8s-ai's diagnostics skill.
//!
//!     cargo run --example k8s_diagnostics -- [--kubeconfig PATH] ["problem description"]
//!
//! Needs a running k8s-ai server (`uv run k8s-ai-server --auth-key KEY` in ~/git/k8s-ai),
//! K8S_AI_API_KEY set to that key, and OPENAI_API_KEY. The kubeconfig defaults to the one
//! k8s-ai's create_readonly_kubeconfig.sh writes, /tmp/k8s-ai-readonly-kubeconfig.yaml.

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;

use ai_six::{BuildOptions, Config, build_agent};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

const ADMIN_URL: &str = "http://localhost:9998";

/// Register the cluster with k8s-ai and return the session token.
fn create_session(api_key: &str, kubeconfig: &str) -> Result<String> {
    let response: Value = reqwest::blocking::Client::new()
        .post(format!("{ADMIN_URL}/sessions"))
        .bearer_auth(api_key)
        .json(&json!({"cluster_name": "kind-k8s-ai", "kubeconfig": kubeconfig, "ttl_hours": 1}))
        .send()
        .context("cannot reach the k8s-ai admin API; is k8s-ai-server running?")?
        .error_for_status()?
        .json()?;
    println!(
        "Registered cluster: {} ({})",
        response["connectivity_status"].as_str().unwrap_or("?"),
        response["connectivity_message"].as_str().unwrap_or("")
    );
    match response["session_token"].as_str() {
        Some(token) => Ok(token.to_string()),
        None => bail!("k8s-ai didn't return a session token: {response}"),
    }
}

fn main() -> Result<()> {
    let mut args: Vec<String> = env::args().skip(1).collect();
    let mut kubeconfig_path = "/tmp/k8s-ai-readonly-kubeconfig.yaml".to_string();
    if let Some(i) = args.iter().position(|a| a == "--kubeconfig") {
        kubeconfig_path = args
            .get(i + 1)
            .cloned()
            .context("--kubeconfig needs a path")?;
        args.drain(i..i + 2);
    }
    let problem = if args.is_empty() {
        "Something in the default namespace isn't running. Find out what and why.".to_string()
    } else {
        args.join(" ")
    };

    let api_key =
        env::var("K8S_AI_API_KEY").context("set K8S_AI_API_KEY to the k8s-ai server key")?;
    let kubeconfig = fs::read_to_string(&kubeconfig_path)
        .with_context(|| format!("cannot read kubeconfig {kubeconfig_path}"))?;
    let session_token = create_session(&api_key, &kubeconfig)?;

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/k8s_diagnostics");
    let mut config = Config::from_file(&dir.join("config.yaml"))?;
    config.system_prompt = config
        .system_prompt
        .map(|p| p.replace("{session_token}", &session_token));
    let mut options = BuildOptions::new(env::current_dir()?, &dir);
    options.observer = Some(Arc::new(|_, _, _| {}));
    let built = build_agent(&config, &options)?;
    for warning in &built.warnings {
        eprintln!("Warning: {warning}");
    }
    let mut agent = built.agent;

    agent.send(
        &problem,
        &mut |chunk| {
            print!("{chunk}");
            let _ = io::stdout().flush();
        },
        &mut |call, result| {
            // Keep the session token out of the printed tool calls
            let arguments = call.arguments.replace(&session_token, "<session>");
            let first = result.lines().next().unwrap_or_default();
            eprintln!("[{}] {arguments}\n  -> {first}", call.name);
        },
    )?;
    println!();
    Ok(())
}
