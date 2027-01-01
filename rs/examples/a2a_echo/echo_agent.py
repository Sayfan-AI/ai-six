#!/usr/bin/env python3
"""A tiny A2A (Agent2Agent, JSON-RPC over HTTP) agent using only the Python standard library.

It has one skill, "Echo Text". Requests containing "slow" start a task that finishes after two
status checks; requests containing "clarify" ask for more input. Prints "listening on <port>"
once ready. The Rust A2A client tests and the a2a_echo example both use it.

    python3 echo_agent.py [port]      # port 0 (the default) picks a free one
"""
from __future__ import annotations

import json
import sys
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

tasks: dict[str, dict] = {}


def text_message(text: str) -> dict:
    return {"kind": "message", "role": "agent", "messageId": str(uuid.uuid4()),
            "parts": [{"kind": "text", "text": text}]}


def make_task(state: str, text: str | None = None, artifact: str | None = None) -> dict:
    task = {"kind": "task", "id": str(uuid.uuid4()), "contextId": str(uuid.uuid4()),
            "status": {"state": state}}
    if text:
        task["status"]["message"] = text_message(text)
    if artifact:
        task["artifacts"] = [{"artifactId": str(uuid.uuid4()), "parts": [{"kind": "text", "text": artifact}]}]
    return task


def handle(method: str, params: dict):
    if method == "message/send":
        message = params["message"]
        text = " ".join(p.get("text", "") for p in message.get("parts", []) if p.get("kind") == "text")
        task_id = message.get("taskId")
        if task_id:  # follow-up on an existing task
            task = tasks[task_id]
            task["status"] = {"state": "completed"}
            task["artifacts"] = [{"artifactId": str(uuid.uuid4()),
                                  "parts": [{"kind": "text", "text": f"echo (follow-up): {text}"}]}]
            return task
        if "clarify" in text:
            task = make_task("input-required", text="Which language should I echo in?")
        elif "slow" in text:
            task = make_task("working", text="Echoing slowly...")
            task["polls_left"] = 2
            task["pending"] = f"echo: {text}"
        else:
            task = make_task("completed", artifact=f"echo: {text}")
        tasks[task["id"]] = task
        return task
    if method == "tasks/get":
        task = tasks[params["id"]]
        if task.get("polls_left"):
            task["polls_left"] -= 1
            if task["polls_left"] == 0:
                task["status"] = {"state": "completed"}
                task["artifacts"] = [{"artifactId": str(uuid.uuid4()),
                                      "parts": [{"kind": "text", "text": task["pending"]}]}]
        return task
    if method == "tasks/cancel":
        task = tasks[params["id"]]
        task["status"] = {"state": "canceled"}
        return task
    raise ValueError(f"unknown method {method}")


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send_json(self, body: dict, status: int = 200) -> None:
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path != "/.well-known/agent-card.json":
            return self.send_json({"error": "not found"}, 404)
        host, port = self.server.server_address[:2]
        self.send_json({
            "name": "Echo Agent", "description": "Echoes text back.", "version": "1.0.0",
            "url": f"http://{host}:{port}/", "protocolVersion": "0.3.0",
            "capabilities": {"streaming": False},
            "defaultInputModes": ["text"], "defaultOutputModes": ["text"],
            "skills": [{"id": "echo", "name": "Echo Text", "description": "Echo the given text back.", "tags": []}],
        })

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))))
        try:
            result = handle(request["method"], request.get("params") or {})
            result = {k: v for k, v in result.items() if k not in ("polls_left", "pending")}
            self.send_json({"jsonrpc": "2.0", "id": request.get("id"), "result": result})
        except (KeyError, ValueError) as e:
            self.send_json({"jsonrpc": "2.0", "id": request.get("id"),
                            "error": {"code": -32602, "message": str(e)}})


if __name__ == "__main__":
    server = ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1]) if len(sys.argv) > 1 else 0), Handler)
    print(f"listening on {server.server_address[1]}", flush=True)
    server.serve_forever()
