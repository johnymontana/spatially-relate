//! Reading the PBF in passes. A pass visits the blocks that hold the
//! kind of element it wants, in file order.
//!
//! The first pass over a file reads every blob and remembers which kinds
//! of element each one holds; later passes seek straight to the blobs
//! they need. In an ordinary extract (nodes, then ways, then relations)
//! that spares a way pass from inflating the node blobs, which are most
//! of the file.

use osmpbf::{BlobDecode, BlobReader, ByteOffset, PrimitiveBlock};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Element kinds, as a bit set.
pub const NODES: u8 = 1;
pub const WAYS: u8 = 2;
pub const RELATIONS: u8 = 4;

/// Whether a pass goes on to the next block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Stop,
}

/// What a run reads: an `.osm.pbf` extract as a file on disk, or its
/// bytes held in memory (a browser upload).
#[derive(Debug, Clone)]
pub enum Input {
    Path(PathBuf),
    Bytes(Vec<u8>),
}

impl Input {
    /// How the input is named in messages and the run record.
    pub fn label(&self) -> String {
        match self {
            Self::Path(p) => p.display().to_string(),
            Self::Bytes(b) => format!("an in-memory extract of {} bytes", b.len()),
        }
    }
}

/// The input as the scans hold it (the bytes behind a refcount, so a
/// pass cursors over them without a copy).
#[derive(Clone)]
enum Store {
    Path(PathBuf),
    Bytes(Arc<[u8]>),
}

/// A PBF file that can be scanned repeatedly.
pub struct Pbf {
    store: Store,
    /// `(byte offset, kinds)` of every data blob, once a whole pass has
    /// seen them all.
    index: Option<Vec<(u64, u8)>>,
}

fn kinds(block: &PrimitiveBlock) -> u8 {
    let mut k = 0;
    for group in block.groups() {
        if group.nodes().next().is_some() || group.dense_nodes().next().is_some() {
            k |= NODES;
        }
        if group.ways().next().is_some() {
            k |= WAYS;
        }
        if group.relations().next().is_some() {
            k |= RELATIONS;
        }
    }
    k
}

impl Pbf {
    pub fn open(path: &Path) -> Result<Self, String> {
        if !path.is_file() {
            return Err(format!("not a file: {}", path.display()));
        }
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("osm") || e.eq_ignore_ascii_case("xml"))
        {
            use std::io::Read;
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .and_then(|f| {
                    f.take(crate::xml::MAX_BYTES as u64 + 1)
                        .read_to_end(&mut bytes)
                })
                .map_err(|e| format!("cannot read OSM XML: {e}"))?;
            if bytes.len() > crate::xml::MAX_BYTES {
                return Err("OSM XML exceeds 8 MiB".into());
            }
            return Ok(Self::from_bytes(crate::xml::normalize(bytes)?));
        }
        Ok(Self {
            store: Store::Path(path.to_path_buf()),
            index: None,
        })
    }

    /// An extract held in memory: the whole `.osm.pbf` as one buffer.
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Self {
            store: Store::Bytes(bytes.into()),
            index: None,
        }
    }

    fn err(&self, e: impl std::fmt::Display) -> String {
        match &self.store {
            Store::Path(p) => format!("cannot read {}: {e}", p.display()),
            Store::Bytes(_) => format!("cannot read the in-memory extract: {e}"),
        }
    }

    /// Visit every block holding any of `wanted`, in file order, until
    /// the visitor stops or fails.
    pub fn scan(
        &mut self,
        wanted: u8,
        mut visit: impl FnMut(&PrimitiveBlock) -> Result<Flow, String>,
    ) -> Result<(), String> {
        match &self.index {
            Some(index) => {
                // A seekable reader over the input jumps to the blobs.
                match &self.store {
                    Store::Path(path) => {
                        let reader =
                            BlobReader::seekable_from_path(path).map_err(|e| self.err(e))?;
                        self.scan_indexed(index, reader, wanted, &mut visit)
                    }
                    Store::Bytes(bytes) => {
                        let reader = BlobReader::new_seekable(Cursor::new(bytes.clone()))
                            .map_err(|e| self.err(e))?;
                        self.scan_indexed(index, reader, wanted, &mut visit)
                    }
                }
            }
            None => {
                // The first pass streams every blob; a seekable input
                // (both kinds are) reports offsets, so the index lands.
                let reader: Box<dyn Iterator<Item = osmpbf::Result<osmpbf::Blob>>> =
                    match &self.store {
                        Store::Path(path) => {
                            Box::new(BlobReader::from_path(path).map_err(|e| self.err(e))?)
                        }
                        Store::Bytes(bytes) => Box::new(
                            BlobReader::new_seekable(Cursor::new(bytes.clone()))
                                .map_err(|e| self.err(e))?,
                        ),
                    };
                let mut index = Vec::new();
                let mut complete = true;
                let mut data_blobs = 0u64;
                for blob in reader {
                    let blob = blob.map_err(|e| self.err(e))?;
                    let offset = blob.offset();
                    let BlobDecode::OsmData(block) = blob.decode().map_err(|e| self.err(e))? else {
                        continue;
                    };
                    data_blobs += 1;
                    let k = kinds(&block);
                    match offset {
                        Some(o) => index.push((o.0, k)),
                        None => complete = false,
                    }
                    if k & wanted != 0 && visit(&block)? == Flow::Stop {
                        complete = false;
                        break;
                    }
                }
                if data_blobs == 0 {
                    return Err(self.err("it holds no OSM data blocks (is it a .osm.pbf file?)"));
                }
                if complete {
                    self.index = Some(index);
                }
                Ok(())
            }
        }
    }

    /// The indexed pass: seek to each blob that holds `wanted` kinds.
    fn scan_indexed<R: std::io::Read + std::io::Seek + Send>(
        &self,
        index: &[(u64, u8)],
        mut reader: BlobReader<R>,
        wanted: u8,
        visit: &mut dyn FnMut(&PrimitiveBlock) -> Result<Flow, String>,
    ) -> Result<(), String> {
        for (offset, k) in index {
            if k & wanted == 0 {
                continue;
            }
            let block = reader
                .blob_from_offset(ByteOffset(*offset))
                .and_then(|blob| blob.to_primitiveblock())
                .map_err(|e| self.err(e))?;
            if visit(&block)? == Flow::Stop {
                break;
            }
        }
        Ok(())
    }
}
