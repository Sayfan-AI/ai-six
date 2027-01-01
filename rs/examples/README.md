# AI-6 Rust examples

Run them from `rs/` with `cargo run --example <name>`. They all use FreeAI's free OpenAI-compatible API by default and read the key from `OPENAI_API_KEY`. The code-only examples also honor `OPENAI_BASE_URL` and `AI6_MODEL`; the config-file examples take the same settings from their `config.yaml`.

| Example | Shows | Run |
|--|--|--|
| `hello_agent` | The smallest program: an agent with the built-in tools, configured in code | `cargo run --example hello_agent -- "What is this project about?"` |
| `custom_tool` | Implementing the `Tool` trait and giving an agent only your tool | `cargo run --example custom_tool -- README.md` |
| `mcp_notes` | Tools from an MCP server over stdio (`notes_server.py`, stdlib-only Python) | `cargo run --example mcp_notes` |
| `a2a_echo` | Another agent's skills as tools over A2A (`echo_agent.py`, stdlib-only Python), including a long-running task | `cargo run --example a2a_echo` |
| `github_analyzer` | A config-file agent with a templated system prompt, using `gh` through `bash`; port of `py/examples/github-analyzer` | `cargo run --example github_analyzer -- <github_username>` |
| `cli_program_builder` | Multi-agent: a project manager with developer and tester sub-agents that build a Rust CLI program; counterpart of `py/examples/cli-program-builder` | `cargo run --example cli_program_builder -- --output-dir /tmp/projects "a CLI that ..."` |
| `k8s_diagnostics` | An SRE agent that diagnoses a Kubernetes cluster through the [k8s-ai](https://github.com/the-gigi/k8s-ai) A2A agent, registering the cluster with a read-only kubeconfig first; counterpart of `py/examples/a2a-test`. Needs a running `k8s-ai-server` and `K8S_AI_API_KEY` | `cargo run --example k8s_diagnostics -- [--kubeconfig PATH] ["problem"]` |

`github_analyzer` needs an authenticated `gh` CLI. `cli_program_builder` needs `cargo`; without a description it asks interactively.
