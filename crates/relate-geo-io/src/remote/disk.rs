//! Optional cross-process reuse of completed ranges. One directory lock
//! coordinates writers and eviction. The digest covers both the bytes and
//! their identity, so interrupted or misplaced entries are cache misses.
use bytes::Bytes;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};

const DEFAULT_LIMIT: u64 = 64 * 1024 * 1024;
const CHECKSUM: u64 = 32;
static LOCAL: Mutex<()> = Mutex::new(());

#[derive(Debug)]
pub(super) struct Disk {
    dir: PathBuf,
    limit: u64,
    url: String,
    version: String,
    valid: AtomicBool,
}

impl Disk {
    // Called only after this invocation revalidated the object via its
    // suffix. None means purge any old data for this URL and bypass.
    pub(super) fn open(url: &str, etag: Option<&str>, length: u64) -> Option<Self> {
        let root = std::env::var_os("RELATE_GEO_RANGE_CACHE").filter(|s| !s.is_empty())?;
        if url.contains(['?', '#', '@']) {
            return None;
        }
        let limit = match std::env::var("RELATE_GEO_RANGE_CACHE_BYTES") {
            Ok(s) => s.parse().ok()?,
            Err(_) => DEFAULT_LIMIT,
        };
        if limit == 0 {
            return None;
        }
        let dir = PathBuf::from(root).join("relate-geo-ranges-v1");
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(&dir).ok()?;
        let meta = dir.symlink_metadata().ok()?;
        if !meta.is_dir() {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return None;
            }
        }
        let cache = Self {
            dir,
            limit,
            url: format!("{:x}", Sha256::digest(url.as_bytes())),
            version: format!(
                "{:x}",
                Sha256::new()
                    .chain_update(length.to_le_bytes())
                    .chain_update(etag.unwrap_or_default().as_bytes())
                    .finalize()
            ),
            valid: AtomicBool::new(etag.is_some()),
        };
        cache.locked(|| cache.prune(0)).ok()?;
        etag.map(|_| cache)
    }

    fn locked<T>(&self, work: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let _local = LOCAL.lock().unwrap_or_else(|e| e.into_inner());
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join("lock"))?;
        lock.try_lock()?;
        work()
    }

    // Never enumerate or remove files outside our own naming convention.
    fn prune(&self, extra: u64) -> io::Result<()> {
        let mut total = extra;
        let mut files = vec![];
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str().and_then(|s| s.strip_suffix(".range")) else {
                continue;
            };
            if name.len() != 160
                || !name.bytes().all(|c| c.is_ascii_hexdigit())
                || !entry.file_type()?.is_file()
            {
                continue;
            }
            if name.starts_with(&self.url)
                && (!self.valid.load(Ordering::Relaxed) || !name[64..].starts_with(&self.version))
            {
                fs::remove_file(entry.path())?;
                continue;
            }
            let meta = entry.metadata()?;
            total = total.saturating_add(meta.len());
            files.push((meta.modified()?, entry.path(), meta.len()));
        }
        files.sort_unstable();
        for (_, path, size) in files {
            if total <= self.limit {
                break;
            }
            fs::remove_file(path)?;
            total -= size;
        }
        Ok(())
    }

    fn name(&self, r: &Range<u64>) -> String {
        format!(
            "{}{}{:016x}{:016x}.range",
            self.url, self.version, r.start, r.end
        )
    }

    pub(super) fn invalidate(&self) {
        self.valid.store(false, Ordering::Relaxed);
        let _ = self.locked(|| self.prune(0));
    }

    pub(super) fn get(&self, r: &Range<u64>) -> Option<Bytes> {
        let len = r.end - r.start;
        if !self.valid.load(Ordering::Relaxed) || len.checked_add(CHECKSUM)? > self.limit {
            return None;
        }
        self.locked(|| {
            let name = self.name(r);
            let path = self.dir.join(&name);
            let meta = path.symlink_metadata()?;
            if !meta.is_file() {
                return Ok(None);
            }
            let mut data = vec![];
            if meta.len() == CHECKSUM + len {
                File::open(&path)?.take(meta.len()).read_to_end(&mut data)?;
                if data.len() as u64 == meta.len() {
                    let digest = Sha256::new()
                        .chain_update(name.as_bytes())
                        .chain_update(&data[32..])
                        .finalize();
                    if data[..32] == digest[..] {
                        return Ok(Some(Bytes::from(data).slice(32..)));
                    }
                }
            }
            fs::remove_file(path)?;
            Ok(None)
        })
        .ok()
        .flatten()
    }

    pub(super) fn put(&self, r: &Range<u64>, data: &[u8]) {
        let size = data.len() as u64 + CHECKSUM;
        if size > self.limit {
            return;
        }
        let _ = self.locked(|| {
            if !self.valid.load(Ordering::Relaxed) {
                return Ok(());
            }
            let name = self.name(r);
            let path = self.dir.join(&name);
            if path.exists() {
                return Ok(());
            }
            self.prune(size)?;
            let digest = Sha256::new()
                .chain_update(name.as_bytes())
                .chain_update(data)
                .finalize();
            let mut file = File::create_new(path)?;
            file.write_all(&digest)?;
            file.write_all(data)
        });
    }
}
