# Native extension releases

A source build and a downloadable package have different verification
steps. See [local installation](../README.md#install-all-ten-extensions)
for the source path. A public package is supported only for a target with
a successful record for that exact release. Check the
[release list](https://github.com/johnymontana/spatially-relate/releases)
before trying a GitHub install.

## Target status

| Target | Runner | Asset suffix | Evidence at introduction |
|---|---|---|---|
| x86_64-unknown-linux-gnu | ubuntu-24.04 | `-linux-amd64.tar.gz` | Local rehearsal of all ten debug binaries on Linux x86-64, Relate 1.7.0. Public release unverified |
| aarch64-unknown-linux-gnu | ubuntu-24.04-arm | `-linux-arm64.tar.gz` | Unsupported pending a successful target rehearsal |
| aarch64-apple-darwin | macos-15 | `-darwin-arm64.tar.gz` | Unsupported pending a successful target rehearsal |
| x86_64-apple-darwin | macos-15-intel | `-darwin-amd64.tar.gz` | Unsupported pending a successful target rehearsal |

Verify the [runner labels](https://github.com/actions/runner-images#available-images)
when changing the matrix. The [Relate selector](https://github.com/relatedb/relate/blob/v1.7.0/surfaces/relate-cli/src/extensions/github.rs#L240-L258)
expects a single matching package prefix and platform suffix. Put exactly
two regular files at the root of a gzip-compressed USTAR archive,
`extension.json` and the executable named after the package. A wrapping
directory, a directory entry or extended metadata breaks the host's
closed unpack format. Relate 1.7 rejects added license files. Run the
unpacked executable directly with `--license` to read the embedded
software terms and notice without a database. Promotion verifies that
output and provides the same `LICENSE` and `NOTICE` beside the archives
in `SHA256SUMS`. See [source and redistribution checks](attribution.md).

## Rehearse before promotion

Use the [manual workflow](../.github/workflows/release.yml) with the
package and manifest version. Leave **Publish** off. Each native runner
builds the locked package, checks the version against Cargo metadata and
uses the installed Relate 1.7.0 CLI. The rehearsal supplies a tag lookup,
release document and actual archive through the host's loopback test
endpoints. A fresh temporary config contains the test pin. No release,
GitHub token or shared extension registry is involved.

Each runner checks that a runner-name suffix is rejected, installs the
real tarball through `--github`, checks the mount and executes a
[command-specific fixture](../tests/release/rehearse.py). Inspect the
`native-*` artifacts for the log, archive and JSON query result. The
`verified` artifact collects the four targets with `SHA256SUMS`.
Missing logs, failed commands, inconsistent versions, mixed commits and
changed bytes stop promotion.

To reproduce one target locally, use its native host and target triple.
For example, from the repository root on Linux x86-64 with Python 3.10+
and the toolchain in the README, run

```sh
cargo build --locked --release -p geo-import --target x86_64-unknown-linux-gnu
python3 tests/release/rehearse.py geo-import 0.4.0 x86_64-unknown-linux-gnu \
  target/x86_64-unknown-linux-gnu/release/geo-import target/rehearsal
```

The four-place fixture should return `total: 4`. The other commands use
their own controls, including a 500 m cut, 1,000 m route, two-stop feed
and 23 directed drive segments.

To release intentionally, select **Publish** on a manual run from
`main`. That run rebuilds and rehearses every archive before creating
a new release at the tested commit. It does not replace an existing
release. GitHub serves a digest per asset. Compare a downloaded archive
against the published checksum before using it. Keep the workflow run
link with the release record for each supported platform.
