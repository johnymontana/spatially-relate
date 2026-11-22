//! A synthetic Overture-like `places` GeoParquet file, shared by the
//! GeoParquet unit tests and `examples/make_fixtures.rs` (which writes the
//! committed `fixtures/adversarial/places.parquet`). Not a test target.
//!
//! Row `i` is a point at `(-123 + i * 0.001, 45)`, so rows are sorted
//! west to east and a small row-group size gives row groups that a bbox
//! clip can prune.

use arrow_array::builder::{ListBuilder, MapBuilder, StringBuilder};
use arrow_array::types::Int32Type;
use arrow_array::{
    Array, ArrayRef, BinaryArray, Decimal128Array, DictionaryArray, Float32Array, Float64Array,
    Int32Array, ListArray, RecordBatch, StringArray, StructArray, TimestampMicrosecondArray,
};
use arrow_buffer::{NullBuffer, OffsetBuffer};
use arrow_schema::{DataType, Field, Fields};
use parquet::arrow::ArrowWriter;
use parquet::file::metadata::KeyValue;
use parquet::file::properties::WriterProperties;
use std::path::Path;
use std::sync::Arc;

/// 2026-11-18T00:00:00Z in seconds since the epoch.
const RELEASE_EPOCH_S: i64 = 1_794_960_000;

/// How to write the file.
pub struct PlacesFile {
    pub rows: usize,
    pub row_group_size: usize,
    /// `float` covering leaves (as Overture writes them) instead of `double`.
    pub float32_bbox: bool,
    /// Declare the GeoParquet 1.1 `covering.bbox` in the `geo` metadata.
    pub declare_covering: bool,
    /// Write the `geo` key-value metadata at all.
    pub geo_metadata: bool,
    /// The raw JSON of the `crs` member; `None` omits the member.
    pub crs: Option<String>,
    pub encoding: String,
    /// Every n-th row has a null bbox struct.
    pub null_bbox_every: Option<usize>,
    /// This row's geometry is not WKB.
    pub bad_wkb_at: Option<usize>,
    /// This row's geometry is null.
    pub null_geometry_at: Option<usize>,
}

impl Default for PlacesFile {
    fn default() -> Self {
        Self {
            rows: 1000,
            row_group_size: 100,
            float32_bbox: false,
            declare_covering: true,
            geo_metadata: true,
            crs: None,
            encoding: "WKB".into(),
            null_bbox_every: None,
            bad_wkb_at: None,
            null_geometry_at: None,
        }
    }
}

/// The x of row `i`.
pub fn place_x(i: usize) -> f64 {
    -123.0 + i as f64 * 0.001
}

/// The y of every row.
pub const PLACE_Y: f64 = 45.0;

fn wkb_point(x: f64, y: f64) -> Vec<u8> {
    let mut b = vec![1u8];
    b.extend(1u32.to_le_bytes());
    b.extend(x.to_le_bytes());
    b.extend(y.to_le_bytes());
    b
}

fn utf8(name: &str) -> Arc<Field> {
    Arc::new(Field::new(name, DataType::Utf8, true))
}

pub fn write_places(path: &Path, f: &PlacesFile) {
    let n = f.rows;
    let ids: Vec<String> = (0..n).map(|i| format!("place-{i:04}")).collect();
    let geometry: BinaryArray = (0..n)
        .map(|i| {
            if f.null_geometry_at == Some(i) {
                None
            } else if f.bad_wkb_at == Some(i) {
                Some(vec![1u8, 2, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF])
            } else {
                Some(wkb_point(place_x(i), PLACE_Y))
            }
        })
        .collect::<Vec<Option<Vec<u8>>>>()
        .iter()
        .map(|o| o.as_deref())
        .collect();

    // The covering bbox, in Overture's field order. `float` leaves are
    // rounded outward, as Overture's are.
    let xs: Vec<f64> = (0..n).map(place_x).collect();
    let leaf = |values: Vec<f64>, down: bool| -> (DataType, ArrayRef) {
        if f.float32_bbox {
            let v: Vec<f32> = values
                .iter()
                .map(|v| {
                    let r = *v as f32;
                    if down && f64::from(r) > *v {
                        r.next_down()
                    } else if !down && f64::from(r) < *v {
                        r.next_up()
                    } else {
                        r
                    }
                })
                .collect();
            (DataType::Float32, Arc::new(Float32Array::from(v)))
        } else {
            (DataType::Float64, Arc::new(Float64Array::from(values)))
        }
    };
    let leaves = [
        ("xmin", leaf(xs.clone(), true)),
        ("xmax", leaf(xs.clone(), false)),
        ("ymin", leaf(vec![PLACE_Y; n], true)),
        ("ymax", leaf(vec![PLACE_Y; n], false)),
    ];
    let bbox_fields: Fields = leaves
        .iter()
        .map(|(name, (ty, _))| Field::new(*name, ty.clone(), true))
        .collect();
    let bbox_nulls = f
        .null_bbox_every
        .map(|every| NullBuffer::from((0..n).map(|i| i % every != 0).collect::<Vec<bool>>()));
    let bbox = StructArray::new(
        bbox_fields,
        leaves.into_iter().map(|(_, (_, a))| a).collect(),
        bbox_nulls,
    );

    // names: struct { primary, wikidata (always null), common: map }.
    let primary: StringArray = (0..n).map(|i| Some(format!("Place {i}"))).collect();
    let wikidata: StringArray = (0..n).map(|_| None::<String>).collect();
    let mut common = MapBuilder::new(None, StringBuilder::new(), StringBuilder::new());
    for i in 0..n {
        if i > 0 {
            common.keys().append_value("en");
            common.values().append_value(format!("Place {i}"));
            common.keys().append_value("es");
            common.values().append_value(format!("Lugar {i}"));
        }
        common.append(true).unwrap();
    }
    let common = common.finish();
    let names = StructArray::new(
        vec![
            utf8("primary"),
            utf8("wikidata"),
            Arc::new(Field::new("common", common.data_type().clone(), true)),
        ]
        .into(),
        vec![Arc::new(primary), Arc::new(wikidata), Arc::new(common)],
        Some(NullBuffer::from(
            (0..n).map(|i| i != 2).collect::<Vec<bool>>(),
        )),
    );

    let mut categories = ListBuilder::new(StringBuilder::new());
    for i in 0..n {
        if i > 0 {
            categories.values().append_value("cafe");
            categories.values().append_value("coffee_shop");
        }
        categories.append(true);
    }
    let categories = categories.finish();

    let freeform: StringArray = (0..n).map(|i| Some(format!("{i} Main St"))).collect();
    let locality: StringArray = (0..n).map(|_| Some("Portland")).collect();
    let address = StructArray::new(
        vec![utf8("freeform"), utf8("locality")].into(),
        vec![Arc::new(freeform), Arc::new(locality)],
        None,
    );
    let addresses = ListArray::new(
        Arc::new(Field::new("item", address.data_type().clone(), true)),
        OffsetBuffer::from_lengths(std::iter::repeat_n(1, n)),
        Arc::new(address),
        None,
    );

    let confidence: Float64Array = (0..n)
        .map(|i| if i % 10 == 3 { None } else { Some(0.5) })
        .collect();
    let version: Int32Array = (0..n as i32).collect::<Vec<i32>>().into();
    let updated = TimestampMicrosecondArray::from(
        (0..n as i64)
            .map(|i| (RELEASE_EPOCH_S + i) * 1_000_000)
            .collect::<Vec<i64>>(),
    )
    .with_timezone("UTC");
    let price = Decimal128Array::from((0..n as i128).map(|i| 100 + 25 * i).collect::<Vec<i128>>())
        .with_precision_and_scale(10, 2)
        .unwrap();
    let blob: BinaryArray = (0..n).map(|_| Some(&[0u8, 1][..])).collect();
    let kind: DictionaryArray<Int32Type> = (0..n)
        .map(|i| if i % 2 == 0 { "bank" } else { "cafe" })
        .collect();

    let columns: Vec<(&str, ArrayRef, bool)> = vec![
        ("id", Arc::new(StringArray::from(ids)), true),
        ("geometry", Arc::new(geometry), true),
        ("bbox", Arc::new(bbox), true),
        ("names", Arc::new(names), true),
        ("categories", Arc::new(categories), true),
        ("addresses", Arc::new(addresses), true),
        ("confidence", Arc::new(confidence), true),
        ("version", Arc::new(version), true),
        ("updated", Arc::new(updated), true),
        ("price", Arc::new(price), true),
        ("blob", Arc::new(blob), true),
        ("kind", Arc::new(kind), true),
    ];
    let batch = RecordBatch::try_from_iter_with_nullable(columns).unwrap();

    let props = WriterProperties::builder()
        .set_max_row_group_row_count(Some(f.row_group_size))
        .build();
    let file = std::fs::File::create(path).unwrap();
    let mut writer = ArrowWriter::try_new(file, batch.schema(), Some(props)).unwrap();
    if f.geo_metadata {
        let mut column = serde_json::json!({
            "encoding": f.encoding,
            "geometry_types": ["Point"],
            "bbox": [place_x(0), PLACE_Y, place_x(n.saturating_sub(1)), PLACE_Y],
        });
        if let Some(crs) = &f.crs {
            column["crs"] = serde_json::from_str(crs).unwrap();
        }
        if f.declare_covering {
            column["covering"] = serde_json::json!({"bbox": {
                "xmin": ["bbox", "xmin"], "ymin": ["bbox", "ymin"],
                "xmax": ["bbox", "xmax"], "ymax": ["bbox", "ymax"]
            }});
        }
        let geo = serde_json::json!({
            "version": "1.1.0",
            "primary_column": "geometry",
            "columns": {"geometry": column},
        });
        writer.append_key_value_metadata(KeyValue {
            key: "geo".into(),
            value: Some(geo.to_string()),
        });
    }
    writer.write(&batch).unwrap();
    writer.close().unwrap();
}
