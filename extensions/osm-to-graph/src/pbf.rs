//! Reading the PBF in passes. A pass visits the blocks that hold the
//! kind of element it wants, in file order.
//!
//! The first pass over a file reads every blob and remembers which kinds
//! of element each one holds; later passes seek straight to the blobs
//! they need. In an ordinary extract (nodes, then ways, then relations)
//! that spares a way pass from inflating the node blobs, which are most
//! of the file.

use osmpbf::{BlobDecode, BlobReader, ByteOffset, PrimitiveBlock};
use std::path::{Path, PathBuf};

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

/// A PBF file that can be scanned repeatedly.
pub struct Pbf {
    path: PathBuf,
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
        Ok(Self {
            path: path.to_path_buf(),
            index: None,
        })
    }

    fn err(&self, e: impl std::fmt::Display) -> String {
        format!("cannot read {}: {e}", self.path.display())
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
                let mut reader =
                    BlobReader::seekable_from_path(&self.path).map_err(|e| self.err(e))?;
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
            None => {
                let reader = BlobReader::from_path(&self.path).map_err(|e| self.err(e))?;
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
}
