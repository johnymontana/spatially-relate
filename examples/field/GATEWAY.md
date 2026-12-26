# Read-only gateway qualification

The target to qualify is a Raspberry Pi 4 Model B, 4 GiB, Debian
13 arm64, glibc 2.41, ext4 on high-endurance microSD, with a known
supply and cooling configuration. **Physical support is unverified.**
Record actual image digest, kernel, board revision, firmware, cooling,
media model, free space and supply voltage. Repeat for any different
media. The x86-64 control establishes the protocol and test inputs.

## Prepare and verify on each architecture

Use a dedicated unprivileged user. Use the same commit and
`Cargo.lock` on both machines. Install a matching **Relate v1.7.0**
using the [pinned checksums](../../.github/actions/install-relate/action.yml),
stable Rust, Python 3.11+ and coreutils. Record the toolchains.
Prepare dependencies on a connected build machine for that target.
Copy verified artifacts over a trusted channel. These commands also
work locally after staging the compiler, Cargo cache and vendor sources.

```sh
uname -m
getconf GNU_LIBC_VERSION
relate --version
rustc --version
git rev-parse HEAD
cargo build --locked --release --workspace --bins
cargo build --locked --release -p geo-route --example field_gateway
findmnt -T target/release -o FSTYPE,OPTIONS
findmnt -T "${TMPDIR:-/tmp}" -o FSTYPE,OPTIONS
df -h target/release "${TMPDIR:-/tmp}"
python3 examples/field/gateway.py target/release --rounds 20 > gateway.json
```

On a prepared target disconnect WAN and Wi-Fi before the last command.
Use a fresh private TMPDIR with about 1 GiB available for the rehearsal.
Only use volumes permitted for execution. A noexec mount, missing
interpreter, mismatched version or failed expected result is a failed
preflight. Keep the output with the signed build inventory. Match
all ten executable digests and the host digest to the authorized
artifacts for the local architecture. Verify snapshot equality between
targets built from the same source. The runner stages each extension
in its own temporary registry, checks its manifest and initialization
and calls the [release fixture](../../tests/release/rehearse.py)
on an isolated store. It checks query totals, generates the two
inspection IDs and verifies every edge of the bounded drive network.

## Local access boundary

Preparation may write its disposable stores. The gateway worker only
uses an immutable three-node projection, delivered by the trusted
parent over a private pipe after digest verification. The parent
checks the IDs `long` and `shared` at startup. It tests three one-byte
requests, direct `D` (road/0/f, 1,000 m), blocked `B` (up then down,
1,600 m), and return while blocked `R` (null). The parent retains
control of the pipe and snapshot. No TCP server, path arguments,
arbitrary queries, user-supplied headers or remote writes. Do not
forward the pipe or expose the CLI. Access for multiple field clients
would require a separately authenticated and authorized transport.
Keep actual production releases read-only, isolate new editions on a
different volume and never place pending edits in disposable storage.

## Evidence and limits

[Raw x86-64 run](gateway-x86.json) on Debian 13, glibc 2.41, Linux
6.18.64, overlayfs, Rust debug build. Ten command fixtures passed.
One standalone host plus geo-route request took 43.736 ms. Across
20 cold worker starts including reading and checking the projection,
median open was 1.305 ms. Median for **three** requests together over
200 warm pipe cycles was 30 µs. These cover different work. The parent
and worker summed to at most 30,124 KiB sampled after routes. The
largest single child high-water mark across preparation and commands
was 78,688 KiB. Neither measures simultaneous peak usage of every
process. Ten forced worker exits interleaved with ten graceful exits
preserved the snapshot digest. A mismatched digest failed before load.

For hardware acceptance, isolate the gateway in a dedicated cgroup v2,
sample `memory.current`, `memory.peak`, `io.stat`, free bytes,
`/sys/class/thermal/thermal_zone*/temp`, CPU frequency and any firmware
throttling flags before, during and after an eight-hour shift. Log
supply watts and write latency externally. Repeat 20 starts with
network physically disconnected. Validate the trusted release digest,
ID pair, route edges and failed return each time. Use spare media and
a recoverable test image to cut power during staging, after promotion
and under sustained reads. Reboot on the last verified image and repeat
the checks. Reject any mixed edition, lost ID, throttle event causing a
budget breach or missing recovery evidence. These tests, sustained heat,
storage latency, external power, combined peak and ARM64 execution remain
unverified. Process termination is only a software control.
