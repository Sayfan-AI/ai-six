#!/usr/bin/env python3
"""A tiny MCP server over stdio, using only the Python standard library.

It keeps notes in memory and exposes three tools: add_note, list_notes and fail (which always
reports a tool error). The Rust MCP client tests and the mcp_notes example both use it.
"""
from __future__ import annotations

import json
import sys

notes: list[str] = []

TOOLS = [
    {
        "name": "add_note",
        "description": "Add a note and return its number.",
        "inputSchema": {
            "type": "object",
            "properties": {"text": {"type": "string", "description": "The note text"}},
            "required": ["text"],
        },
    },
    {
        "name": "list_notes",
        "description": "List all notes, numbered.",
        "inputSchema": {"type": "object", "properties": {}},
    },
    {
        "name": "fail",
        "description": "Always fails; for testing error handling.",
        "inputSchema": {"type": "object", "properties": {}},
    },
]


def send(message: dict) -> None:
    sys.stdout.write(json.dumps(message) + "\n")
    sys.stdout.flush()


def text_result(text: str, is_error: bool = False) -> dict:
    return {"content": [{"type": "text", "text": text}], "isError": is_error}


def call_tool(name: str, arguments: dict) -> dict:
    if name == "add_note":
        notes.append(arguments["text"])
        return text_result(f"Added note {len(notes)}")
    if name == "list_notes":
        return text_result("\n".join(f"{i}. {note}" for i, note in enumerate(notes, 1)) or "No notes yet.")
    if name == "fail":
        return text_result("this tool always fails", is_error=True)
    raise KeyError(name)


def main() -> None:
    for line in sys.stdin:
        if not line.strip():
            continue
        message = json.loads(line)
        method, msg_id = message.get("method"), message.get("id")
        if msg_id is None:
            continue  # notifications such as notifications/initialized
        params = message.get("params") or {}
        if method == "initialize":
            send({"jsonrpc": "2.0", "id": msg_id, "result": {
                "protocolVersion": params.get("protocolVersion", "2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "notes", "version": "1.0.0"},
            }})
        elif method == "tools/list":
            # Exercise the client's handling of notifications and stray output
            send({"jsonrpc": "2.0", "method": "notifications/message",
                  "params": {"level": "info", "data": "listing tools"}})
            sys.stdout.write("not json-rpc, should be ignored\n")
            send({"jsonrpc": "2.0", "id": msg_id, "result": {"tools": TOOLS}})
        elif method == "tools/call":
            try:
                result = call_tool(params.get("name", ""), params.get("arguments") or {})
                send({"jsonrpc": "2.0", "id": msg_id, "result": result})
            except KeyError:
                send({"jsonrpc": "2.0", "id": msg_id,
                      "error": {"code": -32602, "message": f"unknown tool: {params.get('name')}"}})
        elif method == "ping":
            send({"jsonrpc": "2.0", "id": msg_id, "result": {}})
        else:
            send({"jsonrpc": "2.0", "id": msg_id, "error": {"code": -32601, "message": f"unknown method: {method}"}})


if __name__ == "__main__":
    main()
