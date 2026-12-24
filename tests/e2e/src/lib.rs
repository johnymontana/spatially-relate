//! The end-to-end harness: drives a real `relate` binary. Each [`Env`]
//! has its own temporary XDG config (so installs do not leak) and its own
//! stores.
//!
//! The host is `RELATE_BIN` when set, otherwise `relate` on `PATH`. The
//! suite targets relate >= 1.2.0 (per-batch sessions without a stream
//! cap, `{"data": [...]}` JSON output); an older or missing host makes
//! every test skip with a note locally. CI sets
//! `SPATIALLY_RELATE_REQUIRE_HOST=1` so an unavailable host fails the suite.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

/// The oldest relate release the suite runs against.
pub const MIN_HOST: (u64, u64, u64) = (1, 2, 0);

fn on_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

fn host_version(bin: &Path) -> Option<(u64, u64, u64)> {
    let out = Command::new(bin).arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    // "Relate v1.2.0"
    let v = text.split_whitespace().find(|w| w.starts_with('v'))?;
    let mut parts = v
        .trim_start_matches('v')
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .map(|p| p.parse::<u64>().ok());
    Some((parts.next()??, parts.next()??, parts.next()??))
}

/// The relate binary to test against, or `None` (with a note on stderr)
/// when there is none new enough and a host was not required.
pub fn relate_bin() -> Option<PathBuf> {
    let host = find_host();
    assert!(
        host.is_some() || std::env::var("SPATIALLY_RELATE_REQUIRE_HOST").as_deref() != Ok("1"),
        "SPATIALLY_RELATE_REQUIRE_HOST=1 requires a working Relate CLI for end-to-end tests"
    );
    host
}

fn find_host() -> Option<PathBuf> {
    let bin = match std::env::var_os("RELATE_BIN") {
        Some(p) => {
            let p = PathBuf::from(p);
            if !p.is_file() {
                eprintln!("skipping: RELATE_BIN={} is not a file", p.display());
                return None;
            }
            p
        }
        None => match on_path("relate") {
            Some(p) => p,
            None => {
                eprintln!("skipping: no relate binary (set RELATE_BIN or put relate on PATH)");
                return None;
            }
        },
    };
    match host_version(&bin) {
        Some(v) if v >= MIN_HOST => Some(bin),
        Some(v) => {
            eprintln!(
                "skipping: {} is relate {}.{}.{}; the suite needs >= {}.{}.{}",
                bin.display(),
                v.0,
                v.1,
                v.2,
                MIN_HOST.0,
                MIN_HOST.1,
                MIN_HOST.2
            );
            None
        }
        None => {
            eprintln!("skipping: cannot read a version from {}", bin.display());
            None
        }
    }
}

pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("tests/e2e is two levels under the workspace root")
        .to_path_buf()
}

/// The built executable for a package: whichever of the debug and release
/// builds is newer, so a stale build of the other profile is never
/// tested by accident.
pub fn binary(name: &str) -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("target"));
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for profile in ["release", "debug"] {
        let p = target.join(profile).join(name);
        if let Ok(modified) = std::fs::metadata(&p).and_then(|m| m.modified()) {
            if best.as_ref().is_none_or(|(t, _)| modified > *t) {
                best = Some((modified, p));
            }
        }
    }
    best.map(|(_, p)| p)
        .unwrap_or_else(|| panic!("no built binary for {name}: run `cargo build -p {name}` first"))
}

/// The assembled package directory (`extension.json` + executable) for
/// `package`, built once per test process and shared by every [`Env`].
///
/// The executable is hard-linked to the built binary where the
/// filesystem allows (a copy otherwise). Copying a fresh 50 MB debug
/// binary per test made macOS vet each copy on first exec, which under a
/// parallel test run pushed a child past the host's ten-second
/// first-request deadline.
pub fn dist(package: &str) -> PathBuf {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static ROOT: OnceLock<tempfile::TempDir> = OnceLock::new();
    static DONE: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();
    let mut done = DONE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(p) = done.get(package) {
        return p.clone();
    }
    let root = ROOT.get_or_init(|| tempfile::tempdir().expect("tempdir"));
    let dir = root.path().join(package);
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = workspace_root()
        .join("extensions")
        .join(package)
        .join("package")
        .join("extension.json");
    std::fs::copy(&manifest, dir.join("extension.json")).unwrap();
    let built = binary(package);
    let exe = dir.join(package);
    if std::fs::hard_link(&built, &exe).is_err() {
        std::fs::copy(&built, &exe).unwrap();
    }
    // Run it once here, serially, so the first exec's cost is not paid
    // inside a session with a deadline. (It exits at once: no envelope.)
    let _ = Command::new(&exe)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    done.insert(package.to_string(), dir.clone());
    dir
}

/// A mounted environment: temp XDG config, temp stores, packages
/// assembled and installed on demand.
pub struct Env {
    relate: PathBuf,
    pub dir: tempfile::TempDir,
}

/// The node and relationship totals of a store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub nodes: i64,
    pub relationships: i64,
}

impl Env {
    /// `None` (after a skip note) when no suitable host is available.
    pub fn new() -> Option<Self> {
        let relate = relate_bin()?;
        let env = Self {
            relate,
            dir: tempfile::tempdir().expect("tempdir"),
        };
        // Test runs send no usage metrics.
        let _ = env.cmd().args(["telemetry", "off"]).output();
        Some(env)
    }

    pub fn xdg(&self) -> PathBuf {
        self.dir.path().join("xdg")
    }

    pub fn store(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// A scratch path inside the environment (for exported files).
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub fn cmd(&self) -> Command {
        let mut c = Command::new(&self.relate);
        c.env("XDG_CONFIG_HOME", self.xdg());
        c.env_remove("RELATE_LOGICAL_GRAPH_SIZE_LIMIT");
        // Under a detected agent harness relate caps query output at 100
        // rows and switches piped output to another format. Tests must
        // see every row whoever runs them.
        c.env("RELATE_AGENT_MODE", "0");
        c.env("RELATE_MAX_ROWS", "0");
        c
    }

    /// Install a package into this environment from the process-wide
    /// dist directory (see [`dist`]).
    pub fn install(&self, package: &str) {
        let dist = dist(package);
        let out = self
            .cmd()
            .args(["extension", "install", package, "--from"])
            .arg(&dist)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "install {package}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// `relate run <name> [args] -d <store>` with extra environment
    /// variables, returning the raw output (for tests that expect a
    /// failure or set a store limit).
    pub fn run_raw(
        &self,
        name: &str,
        store: &Path,
        args: &[&str],
        envs: &[(&str, &str)],
    ) -> Output {
        let mut c = self.cmd();
        for (k, v) in envs {
            c.env(k, v);
        }
        c.arg("run")
            .arg(name)
            .args(args)
            .arg("-d")
            .arg(store)
            .output()
            .unwrap()
    }

    /// `relate run <name> [args] -d <store>`; asserts success and returns
    /// stdout (the prose summary and starter queries).
    pub fn run_ext(&self, name: &str, store: &Path, args: &[&str]) -> String {
        let out = self.run_raw(name, store, args, &[]);
        assert!(
            out.status.success(),
            "run {name} {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Run with `--json` and return the parsed run summary.
    pub fn run_json(&self, name: &str, store: &Path, args: &[&str]) -> Value {
        self.run_json_env(name, store, args, &[])
    }

    /// [`Self::run_json`] with extra environment variables (for example
    /// `RELATE_LOGICAL_GRAPH_SIZE_LIMIT` to force a capacity stop).
    pub fn run_json_env(
        &self,
        name: &str,
        store: &Path,
        args: &[&str],
        envs: &[(&str, &str)],
    ) -> Value {
        let mut full: Vec<&str> = args.to_vec();
        full.push("--json");
        let out = self.run_raw(name, store, &full, envs);
        assert!(
            out.status.success(),
            "run {name} {full:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text
            .lines()
            .find(|l| l.trim_start().starts_with('{'))
            .unwrap_or_else(|| panic!("run {name}: no JSON summary in output:\n{text}"));
        serde_json::from_str(line.trim())
            .unwrap_or_else(|e| panic!("run {name}: the summary is not JSON ({e}):\n{line}"))
    }

    /// The truthfulness check, for any package: run with `--json`, and
    /// assert that what the summary says it created is exactly what
    /// appeared in the store, and that the stored run record agrees with
    /// the printed one. Returns the summary.
    ///
    /// Node and relationship totals are taken before and after. A run
    /// that records itself (`summary.recorded`: not a dry run, not a
    /// read-only package) also creates its one `GeoImportRun` node, which
    /// is not part of any phase.
    pub fn run_checked(&self, name: &str, store: &Path, args: &[&str]) -> Value {
        let before = self.totals(store);
        let summary = self.run_json(name, store, args);
        self.assert_summary_matches_store(store, before, &summary);
        summary
    }

    /// The assertion behind [`Self::run_checked`], for callers that ran
    /// the package themselves (with a store limit, say).
    pub fn assert_summary_matches_store(&self, store: &Path, before: Totals, summary: &Value) {
        let after = self.totals(store);
        let n = |k: &str| {
            summary[k]
                .as_i64()
                .unwrap_or_else(|| panic!("summary.{k} missing: {summary}"))
        };
        let recorded = summary["recorded"]
            .as_bool()
            .unwrap_or_else(|| panic!("summary.recorded missing: {summary}"));
        let run_nodes = if recorded { 1 } else { 0 };
        assert_eq!(
            after.nodes - before.nodes,
            n("nodesCreated") - n("nodesDeleted") + run_nodes,
            "nodes: the summary and the store disagree\n{summary}"
        );
        assert_eq!(
            after.relationships - before.relationships,
            n("relationshipsCreated") - n("relationshipsDeleted"),
            "relationships: the summary and the store disagree\n{summary}"
        );
        let phase_rows: i64 = summary["phases"]
            .as_array()
            .expect("summary.phases")
            .iter()
            .map(|p| p["rowsSent"].as_i64().unwrap())
            .sum();
        assert_eq!(
            phase_rows,
            n("rowsSent"),
            "rowsSent is the sum of the phases\n{summary}"
        );
        if !recorded {
            assert_eq!(
                n("rowsSent"),
                0,
                "a dry or read-only run writes nothing\n{summary}"
            );
            return;
        }
        let key = summary["run"].as_str().expect("summary.run");
        let rows = self.query(
            store,
            &format!(
                "MATCH (r:GeoImportRun {{key: '{key}'}}) RETURN r.status AS status, \
                 r.written AS written, r.nodesCreated AS nodes, \
                 r.relationshipsCreated AS rels, r.nextOffset AS next, r.tool AS tool"
            ),
        );
        let rows = rows.as_array().expect("rows");
        assert_eq!(rows.len(), 1, "exactly one run record for {key}");
        assert_eq!(rows[0]["status"], summary["status"]);
        assert_eq!(rows[0]["written"], summary["rowsSent"]);
        assert_eq!(rows[0]["nodes"], summary["nodesCreated"]);
        assert_eq!(rows[0]["rels"], summary["relationshipsCreated"]);
        assert_eq!(rows[0]["next"], summary["nextOffset"]);
        assert_eq!(rows[0]["tool"], summary["tool"]);
    }

    /// Node and relationship totals (zeroes for a store that does not
    /// exist yet).
    pub fn totals(&self, store: &Path) -> Totals {
        if !store.exists() {
            return Totals {
                nodes: 0,
                relationships: 0,
            };
        }
        Totals {
            nodes: self.count(store, "MATCH (n) RETURN count(n) AS c"),
            relationships: self.count(store, "MATCH ()-[r]->() RETURN count(r) AS c"),
        }
    }

    /// `relate query -d <store> --mode json <cypher>`: the rows, as a
    /// JSON array of column-keyed objects.
    pub fn query(&self, store: &Path, cypher: &str) -> Value {
        let out = self
            .cmd()
            .args(["query", "-d"])
            .arg(store)
            .args(["--mode", "json"])
            .arg(cypher)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "query {cypher}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8_lossy(&out.stdout);
        let start = text
            .find('{')
            .unwrap_or_else(|| panic!("query output is not a JSON object:\n{text}"));
        let v: Value = serde_json::from_str(&text[start..])
            .unwrap_or_else(|e| panic!("query output does not parse ({e}):\n{text}"));
        v.get("data")
            .cloned()
            .unwrap_or_else(|| panic!("--mode json output has no `data` array:\n{text}"))
    }

    /// A single integer from a query whose first column is a count.
    pub fn count(&self, store: &Path, cypher: &str) -> i64 {
        let rows = self.query(store, cypher);
        let row = rows
            .as_array()
            .and_then(|r| r.first())
            .unwrap_or_else(|| panic!("no row from: {cypher}"));
        row.as_object()
            .and_then(|o| o.values().next())
            .and_then(Value::as_i64)
            .unwrap_or_else(|| panic!("not an integer from: {cypher}: {row}"))
    }
}

pub fn fixture(name: &str) -> String {
    workspace_root()
        .join("fixtures")
        .join(name)
        .display()
        .to_string()
}
