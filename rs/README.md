# AI-6 (Rust)

A lean Rust port of [AI-6](../README.md). The first version proves the core loop end to end:

- An OpenAI-compatible Chat Completions provider with streaming, which works with OpenAI, [FreeAI](https://www.freeai.com/docs) and Ollama (`http://localhost:11434/v1`).
- The agent loop: stream a reply, run the requested tools, send the results back, and repeat until the model answers (at most 50 model calls per message).
- Built-in tools: `bash`, `read_file`, `write_file` and `edit_file`.
- Sessions saved after every step, in the same JSON format and directory as the Python version.
- The `ai6` CLI.

Not ported yet: MCP and A2A clients, agents as tools, Ollama's native API, session summarization near the context limit, the memory tools and the Slack and Chainlit frontends.

## Usage

```bash
cd rs/
cp config_template.json config.json   # or point --config at the Python CLI's config.json
cargo run --release -- --help
cargo run --release                   # interactive
cargo run --release -- -p "list the files here and summarize the README"
cargo run --release -- --list         # saved sessions
cargo run --release -- -s <session-id> # resume a session, including one started by the Python CLI
```

The config is the same JSON format as `py/frontend/cli/config.json`; `${VAR}` references are expanded from the environment, whole-line `//` comments are allowed, and keys the Rust version doesn't use yet (such as `tools_dirs`) are ignored. Tools run in the current directory unless you pass `--cwd`.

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
