#!/bin/bash

# Remember where we were called from, then change dir to the py directory of AI-6
CALLER_DIR="$PWD"
AI6_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$AI6_ROOT/py"

# Activate venv if not active already
if [[ -z "$VIRTUAL_ENV" || "$VIRTUAL_ENV" != *"ai-six/py/.venv" ]]; then
  source .venv/bin/activate
fi

echo "virtualenv: ${VIRTUAL_ENV}"


# Create memory directories if they don't exist
mkdir -p memory/cli memory/slack memory/chainlit

if [[ "$1" == "update" ]]; then
  uv sync --extra dev
elif [[ "$1" == "rust" ]]; then
  shift  # Drops the first argument ("rust")
  # Tools run in the caller's directory; use rs/config.json if present, else the Python CLI config
  config="$AI6_ROOT/rs/config.json"
  [[ -f "$config" ]] || config="$AI6_ROOT/py/frontend/cli/config.json"
  # Python MCP servers in mcp_tools_dirs need the venv that has the mcp package
  export AI6_MCP_PYTHON="${AI6_MCP_PYTHON:-$AI6_ROOT/py/.venv/bin/python}"
  cd "$CALLER_DIR" && cargo run --release --quiet --manifest-path "$AI6_ROOT/rs/Cargo.toml" -- --config "$config" "$@"
elif [[ "$1" == "cli" ]]; then
  shift  # Drops the first argument ("cli")
  python -m frontend.cli.ai6 "$@"
elif [[ "$1" == "slack" ]]; then
  python -m frontend.slack.app
elif [[ "$1" == "chainlit" ]]; then
  python -m frontend.chainlit.app
elif [[ "$1" == "list-conversations" ]]; then
  # List all conversations in memory
  echo "CLI conversations:"
  ls -1 memory/cli/conversations/ 2>/dev/null | sed 's/\.json$//' || echo "  No conversations found"
  echo
  echo "Slack conversations:"
  ls -1 memory/slack/conversations/ 2>/dev/null | sed 's/\.json$//' || echo "  No conversations found"
  echo
  echo "Chainlit conversations:"
  ls -1 memory/chainlit/conversations/ 2>/dev/null | sed 's/\.json$//' || echo "  No conversations found"
else
  echo 'Usage: ai6.sh <cli | rust | slack | chainlit | list-conversations | update> [--debug]'
  echo
  echo 'CLI options:'
  echo '  ai6.sh cli                     Start a new conversation'
  echo '  ai6.sh cli -c <conversation>   Continue a specific conversation'
  echo '  ai6.sh cli -l                  List available CLI conversations'
  echo
  echo 'Other commands:'
  echo '  ai6.sh list-conversations      List all conversations across all frontends'
fi
