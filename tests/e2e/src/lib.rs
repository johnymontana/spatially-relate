use std::path::{Path, PathBuf};
use std::process::Command;

pub fn relate_bin() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("RELATE_BIN") {
        let p = PathBuf::from(p);
        return p.exists().then_some(p);
    }
    let default = Path::new("/Users/lyonwj/github/relatedb/relate/target/release/relate");
    default.exists().then(|| default.to_path_buf())
}

pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("tests/e2e is two levels under the workspace root")
        .to_path_buf()
}

/// The built executable for a package (debug or release profile).
pub fn binary(name: &str) -> PathBuf {
    let root = workspace_root();
    for profile in ["release", "debug"] {
        let p = root.join("target").join(profile).join(name);
        if p.exists() {
            return p;
        }
    }
    panic!("no built binary for {name}: run `cargo build -p {name}` first");
}

/// A mounted environment: temp XDG config, temp store, package assembled
/// and installed.
pub struct Env {
    relate: PathBuf,
    pub dir: tempfile::TempDir,
}

impl Env {
    pub fn new() -> Option<Self> {
        let relate = relate_bin()?;
        Some(Self {
            relate,
            dir: tempfile::tempdir().expect("tempdir"),
        })
    }

    pub fn xdg(&self) -> PathBuf {
        self.dir.path().join("xdg")
    }

    pub fn store(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub fn cmd(&self) -> Command {
        let mut c = Command::new(&self.relate);
        c.env("XDG_CONFIG_HOME", self.xdg());
        c
    }

    /// Assemble dist/<name> (manifest + binary) and install `--from` it.
    pub fn install(&self, package: &str) {
        let dist = self.dir.path().join("dist").join(package);
        std::fs::create_dir_all(&dist).unwrap();
        let manifest = workspace_root()
            .join("extensions")
            .join(package)
            .join("package")
            .join("extension.json");
        std::fs::copy(&manifest, dist.join("extension.json")).unwrap();
        std::fs::copy(binary(package), dist.join(package)).unwrap();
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

    /// `relate run <name> [args] -d <store>`; returns stdout.
    pub fn run_ext(&self, name: &str, store: &Path, args: &[&str]) -> String {
        let out = self
            .cmd()
            .arg("run")
            .arg(name)
            .args(args)
            .arg("-d")
            .arg(store)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "run {name} {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// `relate query -d <store> --mode json <cypher>`, parsed.
    pub fn query(&self, store: &Path, cypher: &str) -> serde_json::Value {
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
        // The first line may be a telemetry notice; find the JSON array.
        let start = text.find('[').expect("query output has a JSON array");
        serde_json::from_str(&text[start..]).expect("query output parses")
    }
}

pub fn fixture(name: &str) -> String {
    workspace_root()
        .join("fixtures")
        .join(name)
        .display()
        .to_string()
}
