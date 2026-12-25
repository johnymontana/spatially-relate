//! Preflight for local sources. File sizes and accepted batch bytes are
//! separate limits. Neither predicts the peak memory of a decoder.
use crate::Session;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Upload {
    pub plan: bool,
    pub max_transfer_bytes: i64,
    pub max_decoded_bytes: i64,
    pub max_features: i64,
}

impl Upload {
    pub fn requested(&self) -> bool {
        self.plan
            || self.max_transfer_bytes != 0
            || self.max_decoded_bytes != 0
            || self.max_features != 0
    }

    pub fn transfer_limit(&self) -> Option<u64> {
        (self.max_transfer_bytes > 0).then_some(self.max_transfer_bytes as u64)
    }

    /// Return true if the plan was requested and the run is finished.
    /// None means the input is remote and transfer is charged by its reader.
    pub fn preflight(
        &self,
        session: &mut impl Session,
        files: Option<Vec<PathBuf>>,
    ) -> Result<bool, String> {
        if self.max_transfer_bytes < 0 || self.max_decoded_bytes < 0 || self.max_features < 0 {
            return Err("import limits must not be negative".into());
        }
        let mut items = vec![];
        let mut unknown = vec!["rowUpperBound", "decodedMemory"];
        let mut upload = 0u64;
        if let Some(files) = files {
            for path in files {
                let meta = path
                    .metadata()
                    .map_err(|e| format!("cannot size {}: {e}", path.display()))?;
                if !meta.is_file() {
                    return Err("expected a regular file".into());
                }
                let size = meta.len();
                upload = upload.checked_add(size).ok_or("source sizes exceed u64")?;
                if self.transfer_limit().is_some_and(|cap| upload > cap) {
                    return Err("upload exceeds --max-transfer-bytes".into());
                }
                if self.max_decoded_bytes > 0 && upload > self.max_decoded_bytes as u64 {
                    return Err("source bytes exceed --max-decoded-bytes".into());
                }
                if self.plan {
                    items.push(json!({"name":path,"size":size}));
                    if items.len() > 4096 {
                        return Err("more than 4096 files in plan, narrow the source".into());
                    }
                }
            }
        } else {
            unknown.extend(["files", "transferBytes", "projectedBytes"]);
        }
        if self.plan {
            let report = json!({"files":items,"networkBytes":0,"uploadBytes":upload,"rowUpperBound":null,"unknown":unknown});
            let message = report.to_string();
            if message.len() > 768 * 1024 {
                return Err("plan too large, narrow the source".into());
            }
            session.run().detail("plan", report);
            session.finish(&message, &[]).map_err(String::from)?;
        } else {
            session.run().detail("uploadBytes", json!(upload));
        }
        Ok(self.plan)
    }
}
