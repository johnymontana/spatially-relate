//! Reduce accidental disclosure in run history. Never change the operational input.
use serde_json::Value;
use sha2::{Digest, Sha256};

fn address(s: &str) -> bool {
    if !s.contains("://") {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    ["https://", "http://", "s3://"].iter().any(|prefix| {
        lower.match_indices(prefix).any(|(offset, _)| {
            let tail = &s[offset + prefix.len()..];
            tail.contains(['?', '#'])
                || tail
                    .split('/')
                    .next()
                    .is_some_and(|host| host.contains('@'))
        })
    })
}

fn local(s: &str) -> bool {
    let path = s.trim_start_matches('@');
    path.starts_with('/')
        || path.starts_with("./")
        || path.starts_with("../")
        || path.starts_with("~/")
        || path.starts_with('\\')
        || path.starts_with("..\\")
        || path.starts_with(".\\")
        || (path.as_bytes().get(1) == Some(&b':')
            && matches!(path.as_bytes().get(2), Some(b'/' | b'\\')))
}

fn key(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().replace(['_', '-'], "").as_str(),
        "token"
            | "apikey"
            | "password"
            | "secret"
            | "authorization"
            | "accesskey"
            | "signature"
            | "credential"
    )
}

fn masked(s: &str) -> String {
    let digest = Sha256::digest(s.as_bytes());
    format!("private-{:x}", digest)[..24].to_owned()
}

pub fn diagnostic(text: &str) -> String {
    if address(text) {
        "Private URL omitted. Check the source and retry.".to_owned()
    } else {
        text.to_owned()
    }
}

pub(crate) fn private_source(s: &str) -> bool {
    local(s) || address(s)
}

pub(crate) fn source(s: &str) -> String {
    if private_source(s) {
        masked(s)
    } else {
        s.to_owned()
    }
}

pub(crate) fn message(s: &str, input: &str) -> String {
    if !input.is_empty() && private_source(input) {
        diagnostic(&s.replace(input, &masked(input)))
    } else {
        diagnostic(s)
    }
}

// Keep executable local continuations in private command output. In history
// replace exact source arguments, including shell-quoted names with spaces.
pub(crate) fn history(args: &Value, command: &mut Option<String>) -> Value {
    match args {
        Value::String(s) if private_source(s) => {
            let id = masked(s);
            if let Some(line) = command.as_mut() {
                *line = line
                    .replace(&s.replace('\'', "'\"'\"'"), &id)
                    .replace(&s.replace('\'', "'\\''"), &id)
                    .replace(s, &id);
            }
            Value::String(id)
        }
        Value::Array(values) => Value::Array(values.iter().map(|v| history(v, command)).collect()),
        Value::Object(values) => Value::Object(
            values
                .iter()
                .map(|(k, v)| {
                    let value = if key(k) {
                        *command = None;
                        Value::String("[omitted]".into())
                    } else {
                        history(v, command)
                    };
                    (k.clone(), value)
                })
                .collect(),
        ),
        v => v.clone(),
    }
}

pub(crate) fn scrub_addresses(v: &mut Value) {
    match v {
        Value::String(text) if address(text) => *text = masked(text),
        Value::Object(obj) => obj.values_mut().for_each(scrub_addresses),
        Value::Array(items) => items.iter_mut().for_each(scrub_addresses),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use crate::{Run, Status};
    use serde_json::json;

    #[test]
    fn signed_sources_never_reach_summaries_or_records() {
        for url in [
            "https://public.example/file?signature=CANARY",
            "s3://bucket/path#CANARY",
            "https://CANARY@host/path",
        ] {
            let args = json!({"FILE":url,"nested":[url],"api_key":"CANARY"});
            let mut run = Run::new_at("geo-import", "0", "1", args.clone(), 1, 2);
            run.source = url.into();
            run.detail("reader", json!({"source":url}));
            for status in [Status::Complete, Status::Failed, Status::Window] {
                let result = run.summary(
                    status,
                    Some(format!("repeat {url}")),
                    &format!("read {url}"),
                );
                assert!(!serde_json::to_string(&result).unwrap().contains("CANARY"));
                assert!(!result.row(&args, 1).to_string().contains("CANARY"));
            }
        }
    }

    #[test]
    fn a_public_credit_is_kept_word_for_word_and_nothing_else_is() {
        let credit = "Town, https://d.example/item?id=1";
        let args = json!({"FILE": "/tmp/CANARY/a.parquet"});
        let mut run = Run::new_at("parcel-to-graph", "0", "1", args.clone(), 1, 2);
        run.source = "/tmp/CANARY/a.parquet".into();
        run.public_detail("sources", json!([{"attribution": credit}]));
        run.detail("reader", json!({"attribution": credit}));
        run.credit(format!(". Credit: {credit}"));
        let summary = run.summary(Status::Complete, None, "read /tmp/CANARY/a.parquet");
        assert_eq!(summary.details["sources"][0]["attribution"], credit);
        assert_ne!(summary.details["reader"]["attribution"], credit);
        assert!(summary.message.starts_with("read private-"));
        assert!(summary.message.ends_with(&format!(". Credit: {credit}")));
        let row = summary.row(&args, 1);
        assert_eq!(row["message"], json!(summary.message));
        assert!(!row.to_string().contains("CANARY"));
    }

    #[test]
    fn escaped_scope_metadata_is_not_a_windows_path() {
        let scope = json!({"dependencies": ["[\"yard\",\"join\"]"]}).to_string();
        let args = json!({"scope":scope, "path":r"C:\CANARY\private.csv"});
        let clean = super::history(&args, &mut None);
        assert_eq!(clean["scope"], scope);
        assert!(!clean.to_string().contains("CANARY"));
    }

    #[test]
    fn private_history_keeps_cursor_without_persisting_local_input() {
        let path = "/tmp/CANARY dir/report.csv";
        let args = json!({"FILE":path,"label":"Asset"});
        let mut run = Run::new_at("geo-import", "0", "1", args.clone(), 1, 2);
        run.source = path.into();
        let summary = run.summary(
            Status::Window,
            Some(format!("read '{path}' --offset 4")),
            path,
        );
        assert!(summary.continuation.as_ref().unwrap().contains(path));
        let row = summary.row(&args, 1);
        assert!(!row.to_string().contains("CANARY"));
        assert!(row["continuation"]
            .as_str()
            .unwrap()
            .ends_with("--offset 4"));
    }
}
