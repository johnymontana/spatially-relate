# Changelog

Releases of the ten Relate extensions, which share one version and one tag.
The [browser package](browser/CHANGELOG.md) and the
[Python helper](examples/py/CHANGELOG.md) have their own versions.

## Unreleased

- First prebuilt packages, for macOS and Linux on amd64 and arm64. One [install script](docs/native-releases.md#install-a-release) installs or upgrades all ten extensions or the ones you name. No Rust toolchain is needed.
- Linux builds run on glibc 2.34 or newer, the same floor as Relate itself.
- The read-only [MCP adapter](mcp/README.md) is packaged as `spatially-relate-mcp`, so it no longer needs a checkout.
