//! Input convention for the read-only JSON operations. File access is
//! explicit and bounded, even when the file changes after opening.
pub const MAX_BYTES: usize = 32 * 1024 * 1024;

pub fn read(raw: &str) -> Result<String, String> {
    let text = if let Some(path) = raw.strip_prefix('@') {
        #[cfg(target_arch = "wasm32")]
        return Err(format!("use inline JSON in the browser instead of @{path}"));
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::io::Read;
            // Reject named pipes before opening. Recheck the handle in
            // case the target changed between metadata and open.
            let meta = std::fs::metadata(path)
                .map_err(|e| format!("cannot open --request file {path}: {e}"))?;
            if !meta.is_file() {
                return Err("--request requires a regular file".into());
            }
            let file = std::fs::File::open(path)
                .map_err(|e| format!("cannot open --request file {path}: {e}"))?;
            if !file.metadata().is_ok_and(|m| m.is_file()) {
                return Err("--request requires a regular file".into());
            }
            let mut text = String::new();
            file.take(MAX_BYTES as u64 + 1)
                .read_to_string(&mut text)
                .map_err(|e| format!("cannot read --request file {path}: {e}"))?;
            text
        }
    } else {
        raw.to_owned()
    };
    if text.len() > MAX_BYTES {
        Err("--request exceeds 32 MiB, split the input into smaller requests".into())
    } else if text.trim().is_empty() {
        Err("supply --request as inline JSON or @path".into())
    } else {
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_files_and_inline_text_only() {
        assert_eq!(read("a.json").unwrap(), "a.json");
        assert!(read("@definitely-not-a-request-file").is_err());
        assert!(read(" \t\n").is_err());
        assert!(read("@.").is_err());
        assert!(read(&"a".repeat(MAX_BYTES + 1)).is_err());
    }
}
