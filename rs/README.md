# AI-6 (Rust)

A lean Rust port of [AI-6](../README.md). The first version proves the core loop end to end:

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

| Tool | What it does |
|--|--|
| `bash` | Runs `bash -c` in the working directory and returns stdout, stderr and the exit code. Kills the whole process group after `timeout_seconds` (default 120, max 600). Output over 30,000 bytes per stream is truncated in the middle. |
| `read_file` | Returns lines numbered like `cat -n`, with `offset` and `limit` (default 2000 lines). |
| `write_file` | Creates or overwrites a file, creating parent directories. |
| `edit_file` | Replaces an exact string, which must be unique unless `replace_all` is set. |

The Python version has the same four tools with the same behavior; the tests in both are mirrored.

## Development

```bash
cargo test
cargo clippy --all-targets
cargo fmt
```
