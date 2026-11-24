#!/usr/bin/env python3
"""A minimal MCP client for `relate serve --mcp stdio`.

MCP's stdio transport is newline-delimited JSON-RPC 2.0 on the server's
stdin and stdout, so a client needs no SDK: start the process, send
`initialize`, send the `notifications/initialized` notification, then call
`tools/list` and `tools/call`. This file is that and nothing more. It is the
client `docs/recipes/mcp-agent.md` was recorded with, and the benchmark's
store tools (`tools.py`) run on it.

As a library::

    with McpStdio("examples/data/pdx") as mcp:           # read-only by default
        tools = mcp.request("tools/list")["tools"]
        text, is_error = mcp.call("read_cypher", statement="MATCH (n) RETURN count(n) AS n")

As a command, it runs a JSON Lines script of tool calls and prints every
request and response as they crossed the pipe::

    python examples/bench/mcp_client.py examples/data/pdx calls.jsonl
    echo '{"name": "get_schema", "arguments": {"sample_size": 100}}' \
        | python examples/bench/mcp_client.py examples/data/pdx -

`--write` serves the store writable (the server then also lists
`write_cypher`); never point that at a store you want to keep as it is.
"""

from __future__ import annotations

import argparse
import json
import queue
import shutil
import subprocess
import sys
import threading

PROTOCOL = "2025-06-18"


class McpError(RuntimeError):
    """A JSON-RPC error object from the server (not a tool's `isError`)."""


class McpTimeout(McpError):
    """No response within the time allowed. The server process has been
    killed: a statement that is still running cannot be cancelled any other
    way over stdio."""


class McpStdio:
    """One `relate serve --mcp stdio` process and the session on it."""

    def __init__(self, store: str, read_only: bool = True, relate: str | None = None):
        relate = relate or shutil.which("relate")
        if relate is None:
            raise RuntimeError("the relate binary is not on PATH")
        args = [relate, "serve", "--mcp", "stdio", "-d", store]
        if read_only:
            args.append("--read-only")
        self.args = args
        self.transcript: list[tuple[dict, dict | None]] = []
        self._id = 0
        self._proc = subprocess.Popen(
            args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
        )
        # One thread owns the server's stdout, so a request can wait with a
        # timeout; another drains stderr so the server never blocks on it.
        self._lines: queue.Queue[str | None] = queue.Queue()
        self._stderr: list[str] = []
        threading.Thread(target=self._pump_stdout, daemon=True).start()
        threading.Thread(target=self._pump_stderr, daemon=True).start()
        self.server = self.request(
            "initialize",
            {
                "protocolVersion": PROTOCOL,
                "capabilities": {},
                "clientInfo": {"name": "spatially-relate-recipe", "version": "0"},
            },
            timeout=60,
        )
        self.notify("notifications/initialized")

    def _pump_stdout(self) -> None:
        for line in self._proc.stdout:
            self._lines.put(line)
        self._lines.put(None)

    def _pump_stderr(self) -> None:
        for line in self._proc.stderr:
            self._stderr.append(line)

    def _send(self, message: dict) -> None:
        self._proc.stdin.write(json.dumps(message) + "\n")
        self._proc.stdin.flush()

    def notify(self, method: str) -> None:
        message = {"jsonrpc": "2.0", "method": method}
        self._send(message)
        self.transcript.append((message, None))

    def request(self, method: str, params: dict | None = None, timeout: float | None = None) -> dict:
        """Send one request and return its `result`; a JSON-RPC `error` raises.

        With `timeout` (seconds), a response that does not arrive in time
        kills the server and raises `McpTimeout`; the session is then dead.
        """
        self._id += 1
        message = {"jsonrpc": "2.0", "id": self._id, "method": method}
        if params is not None:
            message["params"] = params
        self._send(message)
        try:
            line = self._lines.get(timeout=timeout)
        except queue.Empty:
            self._proc.kill()
            self.transcript.append((message, None))
            raise McpTimeout(f"no response to {method} within {timeout} s; the server was stopped") from None
        if line is None:
            raise McpError("the server closed its output: " + "".join(self._stderr).strip())
        response = json.loads(line)
        self.transcript.append((message, response))
        if "error" in response:
            raise McpError(json.dumps(response["error"]))
        return response["result"]

    def call(self, name: str, timeout: float | None = None, **arguments) -> tuple[str, bool]:
        """Call a tool. Returns its text content and whether it is an error
        (a refused write or a Cypher error comes back as `isError`, not as a
        JSON-RPC error)."""
        result = self.request("tools/call", {"name": name, "arguments": arguments}, timeout=timeout)
        text = "\n".join(c.get("text", "") for c in result.get("content", []) if c.get("type") == "text")
        return text, bool(result.get("isError"))

    @property
    def alive(self) -> bool:
        return self._proc.poll() is None

    def close(self) -> None:
        if self._proc.poll() is None:
            try:
                self._proc.stdin.close()  # the server shuts down when its stdin closes
                self._proc.wait(timeout=30)
            except (OSError, subprocess.TimeoutExpired):
                self._proc.kill()
                self._proc.wait()

    def __enter__(self) -> "McpStdio":
        return self

    def __exit__(self, *exc) -> None:
        self.close()


def _trim(value, limit: int):
    """A JSON value with long strings cut, for printing a transcript."""
    if isinstance(value, str):
        return value if len(value) <= limit else value[:limit] + f"… [{len(value) - limit} more characters]"
    if isinstance(value, list):
        return [_trim(v, limit) for v in value]
    if isinstance(value, dict):
        return {k: _trim(v, limit) for k, v in value.items()}
    return value


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("store", help="the store directory to serve")
    parser.add_argument("script", help="a JSON Lines file of {name, arguments} tool calls, or - for stdin")
    parser.add_argument("--write", action="store_true", help="serve the store writable (adds write_cypher)")
    parser.add_argument("--trim", type=int, default=600, help="cut strings longer than this when printing (0: never)")
    parser.add_argument("--no-list", action="store_true", help="do not send tools/list first")
    args = parser.parse_args(argv)

    source = sys.stdin if args.script == "-" else open(args.script, encoding="utf-8")
    calls = [json.loads(line) for line in source if line.strip() and not line.startswith("#")]
    with McpStdio(args.store, read_only=not args.write) as mcp:
        print("$ " + " ".join(["relate", *mcp.args[1:]]))
        if not args.no_list:
            mcp.request("tools/list")
        for call in calls:
            mcp.request("tools/call", {"name": call["name"], "arguments": call.get("arguments", {})})
        for sent, received in mcp.transcript:
            print("--> " + json.dumps(sent))
            if received is not None:
                shown = received if args.trim == 0 else _trim(received, args.trim)
                print("<-- " + json.dumps(shown))
    return 0


if __name__ == "__main__":
    sys.exit(main())
