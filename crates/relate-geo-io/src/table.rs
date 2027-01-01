//! A plain Parquet table: an index file without geometry, read a row at a
//! time from the row groups whose statistics can hold what is wanted.

use crate::fatal;
#[cfg(feature = "remote")]
use crate::remote::RangeReader;
use arrow_array::cast::AsArray;
use arrow_array::types::{Float64Type, Int64Type};
use arrow_array::{Array, ArrayRef, RecordBatch};
use parquet::arrow::arrow_reader::{
    ArrowReaderMetadata, ArrowReaderOptions, ParquetRecordBatchReader,
    ParquetRecordBatchReaderBuilder,
};
use parquet::arrow::ProjectionMask;
use parquet::file::reader::ChunkReader;
use std::fs::File;
use std::io;
use std::ops::Range;

/// The column types that [`Row`] gives back, so that a caller needs no
/// Arrow crate of its own.
pub use arrow_schema::DataType as Type;

/// Compressed bytes of row groups held at once.
const BATCH_BYTES: u64 = 64 * 1024 * 1024;

type Open =
    dyn Fn(Vec<usize>, ProjectionMask, &[Range<u64>]) -> io::Result<ParquetRecordBatchReader>;

/// An open Parquet file, its footer read.
pub struct Table {
    label: String,
    meta: ArrowReaderMetadata,
    open: Box<Open>,
}

/// One row, its values in the order of the columns asked for.
pub struct Row<'a> {
    columns: &'a [ArrayRef],
    at: usize,
}

impl Row<'_> {
    fn column(&self, i: usize) -> Option<&ArrayRef> {
        self.columns.get(i).filter(|c| !c.is_null(self.at))
    }

    /// A text value; `None` for a null or another type.
    pub fn text(&self, i: usize) -> Option<&str> {
        self.column(i)?
            .as_string_opt::<i32>()
            .map(|c| c.value(self.at))
    }

    /// A 64-bit integer.
    pub fn int(&self, i: usize) -> Option<i64> {
        self.column(i)?
            .as_primitive_opt::<Int64Type>()
            .map(|c| c.value(self.at))
    }

    /// A 64-bit float.
    pub fn float(&self, i: usize) -> Option<f64> {
        self.column(i)?
            .as_primitive_opt::<Float64Type>()
            .map(|c| c.value(self.at))
    }
}

fn load<R: ChunkReader>(label: &str, reader: &R) -> io::Result<ArrowReaderMetadata> {
    // The types of the Parquet schema, whatever Arrow types the writer
    // noted beside them.
    let options = ArrowReaderOptions::new().with_skip_arrow_metadata(true);
    ArrowReaderMetadata::load(reader, options)
        .map_err(|e| fatal(format!("{label}: not a Parquet file: {e}")))
}

fn build<R: ChunkReader + 'static>(
    reader: R,
    meta: &ArrowReaderMetadata,
    groups: Vec<usize>,
    mask: ProjectionMask,
) -> io::Result<ParquetRecordBatchReader> {
    ParquetRecordBatchReaderBuilder::new_with_metadata(reader, meta.clone())
        .with_projection(mask)
        .with_row_groups(groups)
        .build()
        .map_err(|e| fatal(e.to_string()))
}

impl Table {
    /// A local file. `label` names it in messages.
    pub fn local(label: impl Into<String>, file: File) -> io::Result<Self> {
        let label = label.into();
        let meta = load(&label, &file)?;
        let footer = meta.clone();
        Ok(Self {
            label,
            meta,
            open: Box::new(move |groups, mask, _| build(file.try_clone()?, &footer, groups, mask)),
        })
    }

    /// A remote object.
    #[cfg(feature = "remote")]
    pub fn remote(label: impl Into<String>, reader: RangeReader) -> io::Result<Self> {
        let label = label.into();
        let meta = load(&label, &reader)?;
        reader.release();
        let footer = meta.clone();
        Ok(Self {
            label,
            meta,
            open: Box::new(move |groups, mask, ranges| {
                reader.release();
                reader.prefetch(ranges)?;
                build(reader.clone(), &footer, groups, mask)
            }),
        })
    }

    /// The number of rows the footer states.
    pub fn num_rows(&self) -> u64 {
        self.meta.metadata().file_metadata().num_rows().max(0) as u64
    }

    /// One entry of the footer's key-value metadata.
    pub fn key_value(&self, key: &str) -> Option<&str> {
        let all = self.meta.metadata().file_metadata().key_value_metadata()?;
        all.iter().find(|kv| kv.key == key)?.value.as_deref()
    }

    pub fn row_groups(&self) -> usize {
        self.meta.metadata().num_row_groups()
    }

    /// The leaf of a column, by its path.
    fn leaf(&self, column: &str) -> Option<usize> {
        let schema = self.meta.metadata().file_metadata().schema_descr();
        (0..schema.num_columns()).find(|i| schema.column(*i).path().string() == column)
    }

    /// The smallest and largest text in a row group, as bytes. They may be
    /// shortened, and still hold every value between them. `None` when the
    /// file does not say.
    pub fn bounds(&self, group: usize, column: &str) -> Option<(&[u8], &[u8])> {
        let row_group = self.meta.metadata().row_group(group);
        let stats = row_group.column(self.leaf(column)?).statistics()?;
        // The older form compares bytes as signed numbers.
        if stats.is_min_max_deprecated() {
            return None;
        }
        Some((stats.min_bytes_opt()?, stats.max_bytes_opt()?))
    }

    /// Whether a row group is known to have no value in a column.
    pub fn all_null(&self, group: usize, column: &str) -> bool {
        let row_group = self.meta.metadata().row_group(group);
        self.leaf(column)
            .and_then(|leaf| row_group.column(leaf).statistics()?.null_count_opt())
            .is_some_and(|nulls| nulls as i64 == row_group.num_rows())
    }

    /// Visit the rows of `groups` in order. `columns` are names, with a dot
    /// before the field of a struct. Each must be there, with the type that
    /// is given for it.
    pub fn read(
        &self,
        groups: &[usize],
        columns: &[(&str, Type)],
        visit: &mut dyn FnMut(&Row) -> Result<(), String>,
    ) -> io::Result<()> {
        let named = |e: String| fatal(format!("{}: {e}", self.label));
        let parquet = self.meta.metadata();
        let schema = parquet.file_metadata().schema_descr();
        let mut leaves = Vec::with_capacity(columns.len());
        for (name, _) in columns {
            let leaf = self
                .leaf(name)
                .ok_or_else(|| named(format!("it lacks the column '{name}'")))?;
            leaves.push(leaf);
        }
        let mask = ProjectionMask::leaves(schema, leaves.iter().copied());
        let mut waiting = groups.iter().copied().peekable();
        while waiting.peek().is_some() {
            let (mut batch, mut ranges, mut bytes) = (Vec::new(), Vec::new(), 0);
            while let Some(&group) = waiting.peek() {
                let chunks = leaves.iter().map(|leaf| {
                    let (start, len) = parquet.row_group(group).column(*leaf).byte_range();
                    start..start + len
                });
                let more: Vec<Range<u64>> = chunks.collect();
                let size: u64 = more.iter().map(|r| r.end - r.start).sum();
                if !batch.is_empty() && bytes + size > BATCH_BYTES {
                    break;
                }
                bytes += size;
                ranges.extend(more);
                batch.push(group);
                waiting.next();
            }
            for rows in (self.open)(batch, mask.clone(), &ranges)? {
                let rows = rows.map_err(|e| named(e.to_string()))?;
                let found = columns
                    .iter()
                    .map(|(name, ty)| {
                        column_of(&rows, name)
                            .filter(|c| c.data_type() == ty)
                            .ok_or_else(|| named(format!("the column '{name}' is not {ty}")))
                    })
                    .collect::<io::Result<Vec<_>>>()?;
                for at in 0..rows.num_rows() {
                    visit(&Row {
                        columns: &found,
                        at,
                    })
                    .map_err(named)?;
                }
            }
        }
        Ok(())
    }
}

/// A column by name, or a field of a struct column by its dotted path.
fn column_of(rows: &RecordBatch, name: &str) -> Option<ArrayRef> {
    match name.split_once('.') {
        None => rows.column_by_name(name).cloned(),
        Some((column, field)) => rows
            .column_by_name(column)?
            .as_struct_opt()?
            .column_by_name(field)
            .cloned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREAS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/parcels/release/2027.01/areas.parquet"
    );

    #[test]
    fn rows_come_from_the_groups_asked_for() {
        let table = Table::local("areas", File::open(AREAS).unwrap()).unwrap();
        assert_eq!(table.num_rows(), 58);
        assert!(table.row_groups() > 1);
        assert_eq!(table.key_value("parcels:release"), Some("2027.01"));
        let (low, high) = table.bounds(0, "country").unwrap();
        assert!(low <= high && low == b"ca");
        let columns = [
            ("code", Type::Utf8),
            ("name", Type::Utf8),
            ("parcels", Type::Int64),
            ("bbox.xmin", Type::Float64),
        ];
        let all: Vec<usize> = (0..table.row_groups()).collect();
        let (mut rows, mut names) = (0, 0);
        table
            .read(&all, &columns, &mut |r| {
                rows += 1;
                names += usize::from(r.text(1).is_some());
                assert!(r.text(0).is_some() && r.int(2).unwrap() > 0);
                assert!(r.float(3).unwrap() < 0.0 && r.int(0).is_none());
                Ok(())
            })
            .unwrap();
        assert!(rows == 58 && names > 0 && names < 58);
        let mut first = 0;
        table
            .read(&[0], &columns, &mut |_| {
                first += 1;
                Ok(())
            })
            .unwrap();
        assert!(first > 0 && first < 58);
        for (wrong, says) in [
            (("nothing", Type::Utf8), "lacks the column 'nothing'"),
            (("parcels", Type::Utf8), "'parcels' is not Utf8"),
        ] {
            let e = table.read(&all, &[wrong], &mut |_| Ok(())).unwrap_err();
            assert!(e.to_string().contains(says), "{e}");
        }
        let e = table
            .read(&all, &columns, &mut |_| Err("stop".into()))
            .unwrap_err();
        assert_eq!(e.to_string(), "areas: stop");
    }
}
