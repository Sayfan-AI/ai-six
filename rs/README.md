# AI-6 (Rust)

A lean Rust port of [AI-6](../README.md), with the same config and session formats. It covers:

- An OpenAI-compatible Chat Completions provider with streaming, which works with OpenAI, [FreeAI](https://www.freeai.com/docs) and Ollama (`http://localhost:11434/v1`).
- The agent loop: stream a reply, run the requested tools, send the results back, and repeat until the model answers (at most 50 model calls per message).
- Built-in tools: `bash`, `read_file`, `write_file` and `edit_file`, plus the session tools `list_sessions`, `load_session`, `get_session_id` and `delete_session`.
- MCP servers: local scripts in `mcp_tools_dirs` (`.py`, `.sh`, `.js`, as in Python), local commands in `mcp_servers`, and remote servers in `remote_mcp_servers` over the streamable HTTP transport.
- A2A agents from `a2a_servers`: each skill in an agent's card becomes a `<server>_<skill>` tool, running tasks are polled until they finish, and `a2a_task_status` and `a2a_task_cancel` handle slow ones.
- Sub-agents from `agents`, exposed as `agent_<name>` tools. Sub-agents inherit the settings they don't set from their parent, as in Python.
- Session summarization: when a request uses `summary_threshold_ratio` (default 0.8) of the model's context window, the session is summarized into a new one, and the full record is kept in `<id>_detailed_log.json`.
- Sessions saved after every step, in the same JSON format and directory as the Python version.
- The `ai6` CLI, and [examples](examples/README.md).

Not ported: Ollama's native API (its OpenAI-compatible endpoint works), the Python tool modules in `tools_dirs` (the shell tool covers them), the `claude`, `web_fetch` and `slack_post` tools, and the Slack and Chainlit frontends. A2A uses blocking calls with polling instead of Python's background message pump.

## Usage

```bash
cd rs/
cp config_template.json config.json   # or point --config at any Python version config
cargo run --release -- --help
cargo run --release                   # interactive
cargo run --release -- -p "list the files here and summarize the README"
cargo run --release -- --list         # saved sessions
cargo run --release -- -s <session-id> # resume a session, including one started by the Python CLI
```

Configs use the same format as the Python version, in JSON (whole-line `//` comments allowed), YAML or TOML, chosen by extension. `${VAR}` references are expanded from the environment, and keys the Rust version doesn't use (such as `tools_dirs` for Python tool modules, or `checkpoint_interval`, since Rust saves after every step) are ignored. Tools run in the current directory unless you pass `--cwd`.

Python MCP servers from `mcp_tools_dirs` run with `$AI6_MCP_PYTHON`, else `python3`; `./ai6.sh rust` points it at `py/.venv/bin/python`, which has the `mcp` package the bundled servers need. A server given as a command:

```yaml
mcp_servers:
  - name: notes
    command: python3
    args: [examples/mcp_notes/notes_server.py]
remote_mcp_servers:
  - name: weather
    url: http://localhost:8000/mcp
```

## Tools

Every agent gets the built-in and session tools; the others come from the config. `enabled_tools` (only these) or `disabled_tools` (all but these) filter all of them, including the session and A2A task tools, and each sub-agent can set its own list.

### Built-in tools

| Tool | What it does |
|--|--|
| `bash` | Runs `bash -c` in the working directory and returns stdout, stderr and the exit code. Kills the whole process group after `timeout_seconds` (default 120, max 600). Output over 30,000 bytes per stream is truncated in the middle. |
| `read_file` | Returns lines numbered like `cat -n`, with `offset` and `limit` (default 2000 lines). |
| `write_file` | Creates or overwrites a file, creating parent directories. |
| `edit_file` | Replaces an exact string, which must be unique unless `replace_all` is set. |

The Python version has the same four tools with the same behavior; the tests in both are mirrored.

### Session (memory) tools

| Tool | What it does |
|--|--|
| `list_sessions` | Lists the saved sessions in `memory_dir`, with their titles. |
| `get_session_id` | Returns the current session's ID. |
| `load_session` | Switches to a saved session (`session_id`) once the current reply is done. |
| `delete_session` | Deletes a saved session (`session_id`); the current session can't be deleted. |

Sessions are JSON files in `memory_dir` (default `memory/` next to the config), shared with the Python version: a session started by one CLI can be resumed with `-s <id>` in the other.

### Sub-agent tools

Each entry in `agents` becomes an `agent_<name>` tool with one `message` parameter; its `description` tells the parent when to use it. A sub-agent is a full agent with its own session, system prompt, model and tool list, inheriting whatever it doesn't set from its parent:

```yaml
agents:
  - name: developer
    description: Writes and edits code.
    system_prompt: You are a careful Rust developer.
    enabled_tools: [bash, read_file, write_file, edit_file]
  - name: tester
    description: Runs the tests and reports failures.
    enabled_tools: [bash, read_file]
```

See `examples/cli_program_builder` for a project manager with developer and tester sub-agents.

### MCP and A2A tools

- MCP servers (`mcp_tools_dirs`, `mcp_servers`, `remote_mcp_servers`) contribute their tools under the names the server gives them.
- Each skill of an A2A agent in `a2a_servers` becomes a `<server>_<skill name>` tool, with characters other than letters, digits, `_` and `-` replaced by `_` (k8s-ai's "Kubernetes Diagnostics" skill on server `kind-k8s-ai` is `kind-k8s-ai_Kubernetes_Diagnostics`). It takes a `message` and an optional `task_id` to continue a task. Give `api_key` for agents that need a bearer token.
- With any A2A server configured, `a2a_task_status` and `a2a_task_cancel` (`server`, `task_id`) manage tasks still running after `task_timeout` seconds. The Python version also has `a2a_list_tasks` and `a2a_send_message`, because its tasks run in the background.

## Development

```bash
cargo test
cargo clippy --all-targets
cargo fmt
```
