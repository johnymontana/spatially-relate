//! `overture-to-graph` (plan §6.4): Overture Maps themes from local
//! GeoParquet files (or a theme directory). The schema handling is
//! session-free and unit-tested with synthetic parquet fixtures; remote
//! `s3://` reads are refused with a pointer to the deferral note.

pub mod cypher;
pub mod theme;

use relate_geo_child::{session::RealSession, statements, RunRecord, WriteStatus};
use relate_geo_io::Window;
use serde::Deserialize;
use serde_json::Value;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Envelope {
    #[serde(rename = "PATH_OR_URL", default)]
    pub path_or_url: Option<String>,
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub bbox: String,
    #[serde(default)]
    pub release: String,
    #[serde(default)]
    pub connect_places: bool,
    #[serde(default)]
    pub max_rows: i64,
    #[serde(default)]
    pub offset: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Transportation,
    Places,
    Buildings,
    Divisions,
}

#[derive(Debug)]
pub struct Opts {
    pub path: PathBuf,
    pub theme: Theme,
    pub window: Window,
    pub connect_places: bool,
    pub offset: usize,
}

impl Envelope {
    pub fn opts(&self) -> Result<Opts, String> {
        let path = self
            .path_or_url
            .as_ref()
            .ok_or("the PATH_OR_URL positional is required")?;
        if path.starts_with("s3://") || path.starts_with("http://") || path.starts_with("https://")
        {
            return Err(format!(
                "remote reads ({path}) are deferred: download the theme's parquet files locally \
                 (e.g. with the aws CLI or curl) and pass a local path. See docs/recipes/overture.md"
            ));
        }
        let theme = match self.theme.as_str() {
            "transportation" => Theme::Transportation,
            "places" => Theme::Places,
            "buildings" => Theme::Buildings,
            "divisions" => Theme::Divisions,
            other => {
                return Err(format!(
                    "--theme must be transportation|places|buildings|divisions, got '{other}'"
                ))
            }
        };
        let path = PathBuf::from(path);
        if !path.exists() {
            return Err(format!("no such path: {}", path.display()));
        }
        let bbox = if self.bbox.is_empty() {
            None
        } else {
            Some(Window::parse_bbox(&self.bbox)?)
        };
        Ok(Opts {
            path,
            theme,
            window: Window {
                bbox,
                offset: self.offset.max(0) as usize,
                limit: (self.max_rows > 0).then_some(self.max_rows as usize),
            },
            connect_places: self.connect_places,
            offset: self.offset.max(0) as usize,
        })
    }
}

/// One import over the session.
pub fn import(mut session: RealSession, envelope: Envelope) -> Result<(), String> {
    let opts = envelope.opts()?;
    // Schema before the first write.
    session
        .ensure_schema(&[
            statements::range_index("Connector").map_err(|e| e.to_string())?,
            statements::range_index("Segment").map_err(|e| e.to_string())?,
            statements::range_index("Place").map_err(|e| e.to_string())?,
            statements::range_index("Building").map_err(|e| e.to_string())?,
            statements::range_index("Division").map_err(|e| e.to_string())?,
        ])
        .map_err(String::from)?;

    let outcome = match opts.theme {
        Theme::Places => theme::places::run(&mut session, &opts),
        Theme::Buildings => theme::buildings::run(&mut session, &opts),
        Theme::Divisions => theme::divisions::run(&mut session, &opts),
        Theme::Transportation => theme::transportation::run(&mut session, &opts),
    }?;

    session
        .record_run(&RunRecord {
            tool: "overture-to-graph",
            source: opts.path.display().to_string(),
            window: format!("theme={:?} offset={}", opts.theme, opts.offset),
            next_offset: outcome.next_offset,
            written: outcome.written,
        })
        .map_err(String::from)?;
    session
        .report_output(&outcome.summary, &outcome.starters)
        .map_err(String::from)?;
    Ok(())
}

pub struct ThemeOutcome {
    pub written: u64,
    pub next_offset: Option<i64>,
    pub summary: String,
    pub starters: Vec<String>,
}

/// Resolve the parquet files for a path: a single file, or the theme
/// directory's `type=<t>` subdirectories.
pub fn parquet_files(path: &std::path::Path, type_name: &str) -> Result<Vec<PathBuf>, String> {
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    let mut out = Vec::new();
    let type_dir = path.join(format!("type={type_name}"));
    let dir = if type_dir.is_dir() {
        type_dir
    } else {
        path.to_path_buf()
    };
    let mut stack = vec![dir];
    while let Some(d) = stack.pop() {
        for entry in
            std::fs::read_dir(&d).map_err(|e| format!("cannot read {}: {e}", d.display()))?
        {
            let entry = entry.map_err(|e| e.to_string())?;
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().map(|e| e == "parquet").unwrap_or(false) {
                out.push(p);
            }
        }
    }
    out.sort();
    if out.is_empty() {
        return Err(format!("no .parquet files under {}", path.display()));
    }
    Ok(out)
}

/// A budget-stop → continuation offset shared by the theme runners.
pub fn stop_status(status: WriteStatus, written: u64, offset: usize) -> (u64, Option<i64>) {
    match status {
        WriteStatus::Done => (written, None),
        WriteStatus::BudgetExhausted { written: n } => (n as u64, Some((offset + n) as i64)),
    }
}

/// Collect a theme's starter queries.
pub fn starters(label: &str) -> Vec<String> {
    vec![
        format!("MATCH (n:`{label}`) RETURN count(n) AS n"),
        format!("MATCH (n:`{label}`) RETURN n.key, n.geomType LIMIT 10"),
    ]
}

#[allow(unused)]
fn _v(_: Value) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_paths_refuse_clearly() {
        let e: Envelope = serde_json::from_value(serde_json::json!({
            "PATH_OR_URL": "s3://overturemaps-us-west-2/release/2026-01/theme=transportation",
            "theme": "transportation"
        }))
        .unwrap();
        assert!(e.opts().unwrap_err().contains("deferred"));
    }

    #[test]
    fn theme_is_required_and_validated() {
        let e: Envelope = serde_json::from_value(serde_json::json!({
            "PATH_OR_URL": "fixtures"
        }))
        .unwrap();
        assert!(e.opts().unwrap_err().contains("--theme"));
    }
}
