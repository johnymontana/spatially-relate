# spatially-relate-mcp

<!-- mcp-name: io.github.johnymontana/spatially-relate -->

A local [MCP](https://modelcontextprotocol.io/) server that lets an agent run
the [spatially-relate](https://github.com/johnymontana/spatially-relate)
commands on one [Relate](https://github.com/relatedb/relate) graph store:
geometry analysis, routing, store descriptions and match proposals. It starts
read-only and uses only the Python standard library.

It needs the `relate` CLI on `PATH` (or its path in `RELATE_BIN`) and the
[spatially-relate extensions](https://github.com/johnymontana/spatially-relate/blob/main/docs/native-releases.md#install-a-release).
Use the package version that matches the installed extensions.

```json
{
  "mcpServers": {
    "spatially-relate": {
      "command": "uvx",
      "args": ["spatially-relate-mcp", "--database", "/path/to/store"]
    }
  }
}
```

File sources, scoped imports and writes are opt-in. See the
[tool list and options](https://github.com/johnymontana/spatially-relate/blob/main/mcp/README.md).
