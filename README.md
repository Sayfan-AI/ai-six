# AI-6
Agentic AI framework focused on ubiquitous tool using.

![](ai-6.png)

There are two implementations:

- Python, the full-featured one: check out the [py](py/README.md) directory.
- Rust, a newer and leaner port: check out the [rs](rs/README.md) directory.

Both read the same config file format and share the same session files, so either one can resume a session started by the other.

# Tools

Both implementations have a `bash` tool plus `read_file`, `write_file` and `edit_file` (exact-string replacement, which models use far more reliably than `sed` or `patch`). The shell tool covers what the Python version's single-command wrappers (`git`, `kubectl`, `aws`, ...) do. The tool list is not a security boundary: run the agent in a sandbox (container or microVM) and scope its credentials and network access.

See this [link](https://deepwiki.com/Sayfan-AI/ai-six) for a super-deep dive into the project.

# LLM Access

Obviously, it delegates all the heavy lifting to an LLM provider. At the moment it is OpenAI-compatible or Ollama local models.

For OpenAI-compatible LLM providers the environment variable `OPENAI_API_KEY` must be set. To use another OpenAI-compatible service, set `base_url` and the model in the config. For example, for [FreeAI](https://www.freeai.com/docs):

```json
"default_model_id": "auto/coding:free",
"provider_config": {
  "openai": {
    "api_key": "${OPENAI_API_KEY}",
    "base_url": "https://www.freeai.com/api/v1",
    "default_model": "auto/coding:free"
  }
}
```

# Installation & Usage

## Option 1: Install from PyPI (Easiest)

```bash
pip install ai-six

# Use in Python code
from ai_six.agent import Agent
```

## Option 2: Development Setup

Using uv (recommended for development):

```bash
cd py/
uv sync --dev
# Run CLI frontend
uv run python -m frontend.cli.ai6 --help
```

**Note**: Run `uv lock` after dependency changes to maintain reproducible builds.

## Option 3: Traditional Development Setup

After you activate the virtualenv and install the dependencies, you can run an AI-6 frontend using the startup script (`ai6.sh`).

**Example — Run the CLI frontend:**

```
./ai6.sh cli
```

## Building and Publishing the Package

To build the Python package for distribution:

```bash
cd py/
uv build
```

This creates distribution files in `py/dist/`:
- `ai_six-*.whl` (wheel distribution)
- `ai_six-*.tar.gz` (source distribution)

## Publishing to PyPI

Publishing is handled automatically by GitHub Actions when you push a version tag:

```bash
git tag v1.0.0
git push origin v1.0.0
```

This triggers the workflow that builds and publishes the package to PyPI.

**One-time setup**: Add `PYPI_API_TOKEN` to repository secrets in GitHub.
