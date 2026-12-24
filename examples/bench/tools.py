"""The tools a benchmark arm gets over a store: `get_schema` and `read_cypher`.

They are the tools `relate serve --mcp stdio --read-only` offers, called
through `mcp_client.McpStdio`, so an arm sees the surface an MCP client would.
Three things are added here, none of which changes an answer:

- **Read-only twice over.** The server is started with `--read-only`, so it
  holds no writer lease and every write fails in the engine; and its
  `read_cypher` refuses a write or schema statement before running it. This
  class has no method that sends anything else.
- **A time limit.** A statement that runs past `timeout_s` kills the server
  (stdio has no cancel), the tool reports the limit as an error, and the next
  call starts a fresh server.
- **A bounded result.** The server's reply carries the rows and the plan,
  timings and notifications. The tool returns the columns and rows only, at
  most `max_rows` of them, with long strings (WKT) cut; what was cut is said
  in the result, never silently.
"""

from __future__ import annotations

import json

from mcp_client import McpStdio, McpTimeout


class ToolRefusal(Exception):
    """The tool did not return rows: the statement was refused as a write,
    failed in the engine, or ran out of time. The message is what the model
    is told."""


def _clip(value, limit: int, cut: list):
    if isinstance(value, str) and len(value) > limit:
        cut.append(len(value))
        return value[:limit] + "…"
    if isinstance(value, list):
        return [_clip(v, limit, cut) for v in value]
    if isinstance(value, dict):
        return {k: _clip(v, limit, cut) for k, v in value.items()}
    return value


class StoreTools:
    """`get_schema` and `read_cypher` on one store, read-only."""

    def __init__(self, store: str, timeout_s: float = 20.0, max_rows: int = 200, max_string: int = 300):
        self.store = store
        self.timeout_s = timeout_s
        self.max_rows = max_rows
        self.max_string = max_string
        self.calls: list[dict] = []  # every call made, for the transcript
        self._mcp: McpStdio | None = None

    def _session(self) -> McpStdio:
        if self._mcp is None or not self._mcp.alive:
            self._mcp = McpStdio(self.store, read_only=True)
        return self._mcp

    def _call(self, name: str, **arguments) -> str:
        record = {"tool": name, "arguments": arguments}
        self.calls.append(record)
        try:
            text, is_error = self._session().call(name, timeout=self.timeout_s, **arguments)
        except McpTimeout:
            self._mcp = None
            record["error"] = "timeout"
            raise ToolRefusal(
                f"The statement ran longer than {self.timeout_s:g} s and was stopped. "
                "Bound the traversal (a hop limit, a LIMIT, a narrower MATCH) and try again."
            ) from None
        if is_error:
            record["error"] = text
            raise ToolRefusal(text)
        return text

    def get_schema(self) -> str:
        """Labels with their properties and counts, and the relationship
        types between them, as the server reports them (JSON). The whole
        store is examined (`sample_size: -1`): the server's default sample
        can miss a relationship type that only some nodes of a label carry,
        and on `pdx` it misses `REACHABLE`."""
        text = self._call("get_schema", sample_size=-1)
        self.calls[-1]["result_chars"] = len(text)
        return text

    def read_cypher(self, statement: str) -> str:
        """Run one read statement; returns `{"columns", "rows"}` as JSON."""
        reply = json.loads(self._call("read_cypher", statement=statement))
        rows = reply.get("rows", [])
        cut: list[int] = []
        # Relate can cut the reply by row count or byte size before our own limit.
        total = reply.get("rowCap", {}).get("total", len(rows))
        shown = rows[: self.max_rows]
        result = {"columns": reply.get("columns", []), "rows": _clip(shown, self.max_string, cut)}
        if total > len(shown):
            result["truncated"] = f"Showing the first {len(shown)} of {total} rows. Aggregate or add LIMIT."
        if cut:
            result["clipped"] = f"{len(cut)} string values longer than {self.max_string} characters were cut."
        self.calls[-1]["rows"] = total
        return json.dumps(result, ensure_ascii=False)

    def close(self) -> None:
        if self._mcp is not None:
            self._mcp.close()
            self._mcp = None

    def __enter__(self) -> "StoreTools":
        return self

    def __exit__(self, *exc) -> None:
        self.close()
