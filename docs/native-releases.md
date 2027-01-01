# Native extension releases

All eleven extensions ship together under one tag, such as `v0.5.0`. Prebuilt
packages start with that version. Check the
[releases page](https://github.com/johnymontana/spatially-relate/releases)
for what is available, or [build from source](../README.md#install-all-eleven-extensions).

## Install a release

You need [Relate 1.7.0](https://github.com/relatedb/relate/releases/tag/v1.7.0)
on your PATH.

| Platform | Asset suffix | Requires |
|---|---|---|
| Linux x86-64 | `-linux-amd64.tar.gz` | glibc 2.34 or newer, as Relate does |
| Linux ARM64 | `-linux-arm64.tar.gz` | glibc 2.34 or newer |
| Apple silicon Mac | `-darwin-arm64.tar.gz` | macOS |
| Intel Mac | `-darwin-amd64.tar.gz` | macOS |

Relate's GitHub install does not support Windows.

```sh
# All eleven, or only the ones you name
curl -fsSL https://github.com/johnymontana/spatially-relate/releases/latest/download/install.sh | sh
curl -fsSL https://github.com/johnymontana/spatially-relate/releases/latest/download/install.sh | sh -s -- geo-import geo-enrich
```

To read the script first, download it, inspect it and run the local copy.

```sh
curl -fsSLO https://github.com/johnymontana/spatially-relate/releases/latest/download/install.sh
less install.sh
sh install.sh
```

The script only runs `relate extension` commands. Each published copy names one
version and the exact commit it was built from. Relate refuses the install if the
tag points anywhere else, and checks every archive against the SHA-256 that GitHub
recorded.

Run the newest script again to upgrade. It skips packages that are already at that
version, so it also resumes an interrupted install. For an older version, replace
`latest/download` with `download/v0.5.0`.

| Message | What to do |
|---|---|
| Installed another way | A copy came from `--from`, for example a source build. Add `--replace` to remove and reinstall it: `sh install.sh --replace` |
| GitHub refused the request | Each package uses two API requests, and GitHub allows 60 an hour without a login. Wait, or set `GITHUB_TOKEN`, then run it again |
| This relate cannot install pinned GitHub releases | Run `relate upgrade` |

### Install one package without the script

```sh
relate extension install geo-import --github johnymontana/spatially-relate@v0.5.0
```

Relate records the commit and checksum as a pin. It refuses a different tag later
until you add `--re-approve`, or `--approve` with the commit you expect.

### Check or remove an install

`relate extension list` shows each version and source. `relate extension remove geo-import`
removes one. To check a downloaded archive yourself, compare it with `SHA256SUMS` on
the release page. Run an unpacked executable with `--license` to read its software terms.

## One-time setup

A maintainer does this once, before the first release.

1. In **Settings → Actions → General**, allow GitHub Actions to create pull requests.
2. In **Settings → Environments**, create `release`. Add yourself as a required
   reviewer and restrict deployments to `main`. The workflow stops if the
   reviewer is missing, because GitHub would otherwise create an unprotected
   environment and publish at once.
3. In **Settings → General → Releases**, turn on
   [release immutability](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases).
   Published tags and files can then never change.

PyPI is optional and separate from the extensions.

1. Create an environment named `pypi` with the same protection.
2. On PyPI, add a pending [trusted publisher](https://docs.pypi.org/trusted-publishers/)
   for each project, with owner `johnymontana`, repository `spatially-relate` and
   environment `pypi`. No token is stored.

   | PyPI project | Workflow |
   |---|---|
   | `spatially-relate-mcp` | `release.yml` |
   | `spatially-relate` | `python-release.yml` |

3. Set the repository variable `PUBLISH_MCP` to `true`. Later native releases then
   publish the [MCP adapter](../mcp/README.md) to PyPI and list it in the
   [MCP registry](https://modelcontextprotocol.io/registry/about).

## Release the extensions

1. Add user-facing changes under **Unreleased** in the [changelog](../CHANGELOG.md).
2. Run **Actions → Native release → Run workflow** for a dry run. A manual run
   never publishes.
3. Run **Actions → Prepare native or Python release** on `main` with `native` and
   an increment. The first release is `minor`, from 0.4.0 to 0.5.0. A convention
   change needs a major release and an ADR.
4. Review and merge the PR. Approve its checks if GitHub asks.
5. The merge builds and rehearses every archive and waits for `ci` to pass on the
   same commit. Then approve the `release` deployment.

The workflow publishes a complete draft as `vX.Y.Z`, then installs the public release
on all four platforms with the command above. If that last check fails, the release
is already public. Prepare a patch release. Never move a tag or replace a file.

If an earlier job fails, fix the cause and choose **Re-run failed jobs** on the same run.

## Release the Python helper

The [helper](../examples/py/README.md) has its own version and
[changelog](../examples/py/CHANGELOG.md). Run the same preparation workflow with
`python`. Choose `initial` once to publish 0.3.0, then an increment. Merging its PR
publishes to PyPI after `ci` passes and you approve the `pypi` deployment.

## What the rehearsal proves

The [workflow](../.github/workflows/release.yml) builds each package on its own
platform. Linux builds link against glibc 2.34 with
[cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild), and each executable
starts in an AlmaLinux 9 container.

Then [`rehearse.py`](../tests/release/rehearse.py) packs the archives and serves them
to the real Relate 1.7.0 CLI from a loopback server that stands in for GitHub. It uses
a temporary config, no token and no public release. It checks that

- an archive with a runner-name suffix is refused, and so is a tag that moved;
- an upgrade needs approval, and the script supplies it;
- the script leaves a local copy alone until you pass `--replace`;
- a second run changes nothing and sends no request;
- every command mounts and returns the expected answer on its own fixture.

[`verify.py`](../tests/release/verify.py) then requires all 40 archives, one commit and
the same `install.sh` on every platform. The published script is the rehearsed one,
byte for byte.

To reproduce it on Linux x86-64 with Python 3.10 or newer, run

```sh
cargo build --locked --release --workspace --exclude e2e
python3 tests/release/rehearse.py 0.4.0 x86_64-unknown-linux-gnu target/release target/rehearsal
```

Pass the version from `Cargo.toml`. CI runs the same rehearsal on every pull request.

Relate [picks an asset](https://github.com/relatedb/relate/blob/v1.7.0/surfaces/relate-cli/src/extensions/github.rs#L240-L258)
by its package prefix and platform suffix. Each gzip-compressed USTAR archive holds
exactly two files at its root, `extension.json` and the executable. A folder, a license
file or extended metadata breaks the host's closed format, so the
[license text is embedded](attribution.md) and attached beside the archives.
