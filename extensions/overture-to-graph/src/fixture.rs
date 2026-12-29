//! The synthetic Overture-shaped GeoParquet fixtures under
//! `fixtures/overture/` (written by `examples/overture-fixture.rs`, read
//! by the unit tests here and by `tests/e2e/tests/overture.rs`).
//!
//! Every feature is invented. The files have Overture's layout — an `id`
//! column, WKB `geometry`, a `bbox` covering struct of `float` leaves,
//! the `geo` key-value metadata, and the nested columns each theme reads
//! (`names`, `addresses`, `connectors`, `access_restrictions`, …) — and
//! nothing of Overture's data. `fixtures/overture/README.md` draws them.
//!
//! Everything sits on a 0.001-degree lattice whose origin is
//! (-122.680, 45.520), like the OSM fixtures.

use arrow_array::{
    ArrayRef, BinaryArray, BooleanArray, Float32Array, Float64Array, Int32Array, ListArray,
    RecordBatch, StringArray, StructArray,
};
use arrow_buffer::{NullBuffer, OffsetBuffer};
use arrow_schema::{DataType, Field, Fields};
use geo::{BoundingRect, Coord, Geometry, LineString, Point, Polygon};
use parquet::arrow::ArrowWriter;
use parquet::file::metadata::KeyValue;
use parquet::file::properties::WriterProperties;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

/// The lattice origin and step.
pub const X0: f64 = -122.680;
pub const Y0: f64 = 45.520;
pub const STEP: f64 = 0.001;

/// The lattice point `(i, j)`, rounded to the stored precision.
pub fn at(i: f64, j: f64) -> Coord<f64> {
    let round = |v: f64| (v * 1e7).round() / 1e7;
    Coord {
        x: round(X0 + i * STEP),
        y: round(Y0 + j * STEP),
    }
}

/// A column type of a fixture file.
#[derive(Debug, Clone)]
pub enum Ty {
    Text,
    Float,
    Int,
    Bool,
    Struct(Vec<(&'static str, Ty)>),
    List(Box<Ty>),
}

fn list(item: Ty) -> Ty {
    Ty::List(Box::new(item))
}

fn data_type(ty: &Ty) -> DataType {
    match ty {
        Ty::Text => DataType::Utf8,
        Ty::Float => DataType::Float64,
        Ty::Int => DataType::Int32,
        Ty::Bool => DataType::Boolean,
        Ty::Struct(fields) => DataType::Struct(fields_of(fields)),
        Ty::List(item) => DataType::List(Arc::new(Field::new("element", data_type(item), true))),
    }
}

fn fields_of(fields: &[(&'static str, Ty)]) -> Fields {
    fields
        .iter()
        .map(|(name, ty)| Field::new(*name, data_type(ty), true))
        .collect()
}

/// A column of `ty` from JSON values (`None` and JSON null are nulls).
fn array(ty: &Ty, values: &[Option<&Value>]) -> ArrayRef {
    let values: Vec<Option<&Value>> = values.iter().map(|v| v.filter(|x| !x.is_null())).collect();
    match ty {
        Ty::Text => Arc::new(
            values
                .iter()
                .map(|v| v.and_then(Value::as_str))
                .collect::<StringArray>(),
        ),
        Ty::Float => Arc::new(
            values
                .iter()
                .map(|v| v.and_then(Value::as_f64))
                .collect::<Float64Array>(),
        ),
        Ty::Int => Arc::new(
            values
                .iter()
                .map(|v| v.and_then(Value::as_i64).map(|i| i as i32))
                .collect::<Int32Array>(),
        ),
        Ty::Bool => Arc::new(
            values
                .iter()
                .map(|v| v.and_then(Value::as_bool))
                .collect::<BooleanArray>(),
        ),
        Ty::Struct(fields) => {
            let present: Vec<bool> = values.iter().map(|v| v.is_some()).collect();
            let children: Vec<ArrayRef> = fields
                .iter()
                .map(|(name, ty)| {
                    let column: Vec<Option<&Value>> = values
                        .iter()
                        .map(|v| v.and_then(|o| o.get(*name)))
                        .collect();
                    array(ty, &column)
                })
                .collect();
            Arc::new(StructArray::new(
                fields_of(fields),
                children,
                Some(NullBuffer::from(present)),
            ))
        }
        Ty::List(item) => {
            let mut lengths = Vec::with_capacity(values.len());
            let mut present = Vec::with_capacity(values.len());
            let mut flat: Vec<Option<&Value>> = Vec::new();
            for v in &values {
                match v.and_then(Value::as_array) {
                    Some(items) => {
                        lengths.push(items.len());
                        present.push(true);
                        flat.extend(items.iter().map(Some));
                    }
                    None => {
                        lengths.push(0);
                        present.push(false);
                    }
                }
            }
            Arc::new(ListArray::new(
                Arc::new(Field::new("element", data_type(item), true)),
                OffsetBuffer::from_lengths(lengths),
                array(item, &flat),
                Some(NullBuffer::from(present)),
            ))
        }
    }
}

/// Little-endian WKB of the geometry kinds the fixtures use.
fn wkb(g: &Geometry<f64>) -> Vec<u8> {
    fn header(out: &mut Vec<u8>, kind: u32) {
        out.push(1);
        out.extend(kind.to_le_bytes());
    }
    fn coords(out: &mut Vec<u8>, cs: &[Coord<f64>]) {
        out.extend((cs.len() as u32).to_le_bytes());
        for c in cs {
            out.extend(c.x.to_le_bytes());
            out.extend(c.y.to_le_bytes());
        }
    }
    fn polygon(out: &mut Vec<u8>, p: &Polygon<f64>) {
        header(out, 3);
        out.extend((1 + p.interiors().len() as u32).to_le_bytes());
        coords(out, &p.exterior().0);
        for ring in p.interiors() {
            coords(out, &ring.0);
        }
    }
    let mut out = Vec::new();
    match g {
        Geometry::Point(p) => {
            header(&mut out, 1);
            out.extend(p.x().to_le_bytes());
            out.extend(p.y().to_le_bytes());
        }
        Geometry::LineString(l) => {
            header(&mut out, 2);
            coords(&mut out, &l.0);
        }
        Geometry::Polygon(p) => polygon(&mut out, p),
        Geometry::MultiPolygon(m) => {
            header(&mut out, 6);
            out.extend((m.0.len() as u32).to_le_bytes());
            for p in &m.0 {
                polygon(&mut out, p);
            }
        }
        other => panic!("the fixtures have no {other:?}"),
    }
    out
}

/// One feature of a fixture file.
#[derive(Debug, Clone)]
pub struct Row {
    pub id: &'static str,
    pub geometry: Geometry<f64>,
    /// Write bytes that are not WKB in place of the geometry.
    pub corrupt: bool,
    /// The theme's own columns, as one JSON object.
    pub props: Value,
}

fn row(id: &'static str, geometry: Geometry<f64>, props: Value) -> Row {
    Row {
        id,
        geometry,
        corrupt: false,
        props,
    }
}

/// One fixture file.
#[derive(Debug, Clone)]
pub struct Table {
    /// The path under `fixtures/overture/`.
    pub path: &'static str,
    pub theme: &'static str,
    pub feature_type: &'static str,
    pub columns: Vec<(&'static str, Ty)>,
    pub rows: Vec<Row>,
    /// Rows per row group (small, so that a bbox can prune some).
    pub row_group: usize,
}

impl Table {
    /// Write the table as GeoParquet at `root/<path>`.
    pub fn write(&self, root: &Path) {
        let path = root.join(self.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let n = self.rows.len();
        let ids: StringArray = self.rows.iter().map(|r| Some(r.id)).collect();
        let geometry: BinaryArray = self
            .rows
            .iter()
            .map(|r| {
                Some(if r.corrupt {
                    vec![1u8, 2, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]
                } else {
                    wkb(&r.geometry)
                })
            })
            .collect::<Vec<Option<Vec<u8>>>>()
            .iter()
            .map(|b| b.as_deref())
            .collect();

        // The covering bbox: `float` leaves rounded outward, in
        // Overture's field order.
        let rects: Vec<geo::Rect<f64>> = self
            .rows
            .iter()
            .map(|r| r.geometry.bounding_rect().expect("a fixture geometry"))
            .collect();
        let down = |v: f64| {
            let f = v as f32;
            if f64::from(f) > v {
                f.next_down()
            } else {
                f
            }
        };
        let up = |v: f64| {
            let f = v as f32;
            if f64::from(f) < v {
                f.next_up()
            } else {
                f
            }
        };
        let leaf = |values: Vec<f32>| -> ArrayRef { Arc::new(Float32Array::from(values)) };
        let bbox = StructArray::new(
            ["xmin", "xmax", "ymin", "ymax"]
                .iter()
                .map(|name| Field::new(*name, DataType::Float32, true))
                .collect::<Fields>(),
            vec![
                leaf(rects.iter().map(|r| down(r.min().x)).collect()),
                leaf(rects.iter().map(|r| up(r.max().x)).collect()),
                leaf(rects.iter().map(|r| down(r.min().y)).collect()),
                leaf(rects.iter().map(|r| up(r.max().y)).collect()),
            ],
            None,
        );

        let mut columns: Vec<(&str, ArrayRef, bool)> = vec![
            ("id", Arc::new(ids), true),
            ("geometry", Arc::new(geometry), true),
            ("bbox", Arc::new(bbox), true),
        ];
        for (name, ty) in &self.columns {
            let values: Vec<Option<&Value>> =
                self.rows.iter().map(|r| r.props.get(*name)).collect();
            columns.push((name, array(ty, &values), true));
        }
        let constant =
            |v: &'static str| -> ArrayRef { Arc::new(StringArray::from(vec![Some(v); n])) };
        columns.push(("theme", constant(self.theme), true));
        columns.push(("type", constant(self.feature_type), true));
        let batch = RecordBatch::try_from_iter_with_nullable(columns).unwrap();

        let mut extent: Option<geo::Rect<f64>> = None;
        for r in &rects {
            extent = Some(match extent {
                None => *r,
                Some(e) => geo::Rect::new(
                    Coord {
                        x: e.min().x.min(r.min().x),
                        y: e.min().y.min(r.min().y),
                    },
                    Coord {
                        x: e.max().x.max(r.max().x),
                        y: e.max().y.max(r.max().y),
                    },
                ),
            });
        }
        let e = extent.expect("a fixture has rows");
        let geo = json!({
            "version": "1.1.0",
            "primary_column": "geometry",
            "columns": {"geometry": {
                "encoding": "WKB",
                "geometry_types": [],
                "bbox": [e.min().x, e.min().y, e.max().x, e.max().y],
                "covering": {"bbox": {
                    "xmin": ["bbox", "xmin"], "ymin": ["bbox", "ymin"],
                    "xmax": ["bbox", "xmax"], "ymax": ["bbox", "ymax"],
                }},
            }},
        });
        let props = WriterProperties::builder()
            .set_max_row_group_row_count(Some(self.row_group))
            .set_created_by("spatially-relate overture-fixture".to_string())
            .build();
        let file = std::fs::File::create(&path).unwrap();
        let mut writer = ArrowWriter::try_new(file, batch.schema(), Some(props)).unwrap();
        writer.append_key_value_metadata(KeyValue {
            key: "geo".into(),
            value: Some(geo.to_string()),
        });
        writer.write(&batch).unwrap();
        writer.close().unwrap();
    }
}

fn point(i: f64, j: f64) -> Geometry<f64> {
    Geometry::Point(Point(at(i, j)))
}

fn line(points: &[(f64, f64)]) -> Geometry<f64> {
    Geometry::LineString(LineString(points.iter().map(|(i, j)| at(*i, *j)).collect()))
}

/// The rectangle from lattice `(i0, j0)` to `(i1, j1)`.
fn rect(i0: f64, j0: f64, i1: f64, j1: f64) -> Geometry<f64> {
    Geometry::Polygon(Polygon::new(
        LineString(vec![
            at(i0, j0),
            at(i1, j0),
            at(i1, j1),
            at(i0, j1),
            at(i0, j0),
        ]),
        vec![],
    ))
}

fn names() -> Ty {
    Ty::Struct(vec![("primary", Ty::Text)])
}

fn sources() -> Ty {
    list(Ty::Struct(vec![
        ("property", Ty::Text),
        ("dataset", Ty::Text),
        ("record_id", Ty::Text),
    ]))
}

fn source(dataset: &str) -> Value {
    json!([{"property": "", "dataset": dataset, "record_id": "r1"}])
}

/// The places, west to east, in two part files of five. Eleven rows: ten
/// places and one whose geometry is not WKB (in the second part).
pub fn places() -> Vec<Table> {
    let columns = vec![
        ("names", names()),
        (
            "taxonomy",
            Ty::Struct(vec![
                ("primary", Ty::Text),
                ("hierarchy", list(Ty::Text)),
                ("alternates", list(Ty::Text)),
            ]),
        ),
        ("basic_category", Ty::Text),
        (
            "addresses",
            list(Ty::Struct(vec![
                ("freeform", Ty::Text),
                ("locality", Ty::Text),
                ("postcode", Ty::Text),
                ("region", Ty::Text),
                ("country", Ty::Text),
            ])),
        ),
        (
            "brand",
            Ty::Struct(vec![("wikidata", Ty::Text), ("names", names())]),
        ),
        ("websites", list(Ty::Text)),
        ("phones", list(Ty::Text)),
        ("emails", list(Ty::Text)),
        ("socials", list(Ty::Text)),
        ("confidence", Ty::Float),
        ("sources", sources()),
        ("operating_status", Ty::Text),
        ("version", Ty::Int),
    ];
    const NAMES: [&str; 10] = [
        "Lattice Coffee",
        "Main St Books",
        "First Ave Bank",
        "Corner Grocer",
        "Oak St Diner",
        "Riverside Pharmacy",
        "Cross St Bakery",
        "Hill Hardware",
        "The Quiet Bar",
        "East End Cycles",
    ];
    const KINDS: [(&str, &str); 10] = [
        ("cafe", "food_and_drink"),
        ("bookstore", "shopping"),
        ("bank", "financial_service"),
        ("grocery_store", "shopping"),
        ("diner", "food_and_drink"),
        ("pharmacy", "health_and_medical"),
        ("bakery", "food_and_drink"),
        ("hardware_store", "shopping"),
        ("bar", "food_and_drink"),
        ("bicycle_shop", "shopping"),
    ];
    const IDS: [&str; 10] = [
        "place-00", "place-01", "place-02", "place-03", "place-04", "place-05", "place-06",
        "place-07", "place-08", "place-09",
    ];
    let place = |i: usize| {
        let (kind, basic) = KINDS[i];
        let mut props = json!({
            "names": {"primary": NAMES[i]},
            "taxonomy": {
                "primary": kind,
                "hierarchy": [basic, kind],
                "alternates": if i.is_multiple_of(3) { json!(["point_of_interest"]) } else { Value::Null },
            },
            "basic_category": basic,
            "addresses": [{
                "freeform": format!("{} Lattice St", 100 + i * 10),
                "locality": "Rivertown",
                "postcode": "97200",
                "region": "TL-NR",
                "country": "TL",
            }],
            "confidence": 0.5 + i as f64 * 0.05,
            "sources": source(if i.is_multiple_of(2) { "meta" } else { "Microsoft" }),
            "operating_status": "open",
            "socials": [],
            "version": i as i64 + 1,
        });
        if i.is_multiple_of(2) {
            props["brand"] = json!({"wikidata": null, "names": {"primary": format!("Brand {i}")}});
            props["websites"] = json!([
                format!("https://place{i}.example/"),
                "https://second.example/"
            ]);
            props["phones"] = json!([format!("+1503555010{i}")]);
            props["emails"] = json!([format!("hello@place{i}.example")]);
        }
        // Place 7 has neither an address nor a status.
        if i == 7 {
            props["addresses"] = Value::Null;
            props["operating_status"] = Value::Null;
        }
        // One step east per place, a little north of Main St.
        row(
            IDS[i],
            point(i as f64 * 0.4, 0.1 + (i % 3) as f64 * 0.3),
            props,
        )
    };
    let mut second: Vec<Row> = (5..10).map(place).collect();
    let mut bad = row(
        "place-bad",
        point(2.5, 0.2),
        json!({"names": {"primary": "Not A Geometry"}}),
    );
    bad.corrupt = true;
    second.insert(2, bad);
    vec![
        Table {
            path: "places/part-00000.parquet",
            theme: "places",
            feature_type: "place",
            columns: columns.clone(),
            rows: (0..5).map(place).collect(),
            row_group: 3,
        },
        Table {
            path: "places/part-00001.parquet",
            theme: "places",
            feature_type: "place",
            columns,
            rows: second,
            row_group: 3,
        },
    ]
}

/// Six address points along Main St, each inside the building footprint
/// of the same index except `addr-05`, which is on the street. `addr-03`
/// is a unit of `addr-02`'s building, `addr-04` has no number and
/// `addr-05` has no levels.
pub fn addresses() -> Table {
    let address = |i: usize, id: &'static str, number: Option<&str>, unit: Option<&str>| {
        row(
            id,
            point(i as f64 * 0.4 + 0.1, if i == 5 { 0.05 } else { 0.2 }),
            json!({
                "country": "TL",
                "postcode": "97200",
                "street": "Main St",
                "number": number,
                "unit": unit,
                "address_levels": if i == 5 {
                    Value::Null
                } else {
                    json!([{"value": "TL-NR"}, {"value": "Rivertown"}])
                },
                "postal_city": if i.is_multiple_of(2) { json!("Rivertown PO") } else { Value::Null },
                "sources": source("OpenAddresses"),
                "version": 1,
            }),
        )
    };
    Table {
        path: "addresses/part-00000.parquet",
        theme: "addresses",
        feature_type: "address",
        columns: vec![
            ("country", Ty::Text),
            ("postcode", Ty::Text),
            ("street", Ty::Text),
            ("number", Ty::Text),
            ("unit", Ty::Text),
            (
                "address_levels",
                list(Ty::Struct(vec![("value", Ty::Text)])),
            ),
            ("postal_city", Ty::Text),
            ("sources", sources()),
            ("version", Ty::Int),
        ],
        rows: vec![
            address(0, "addr-00", Some("100"), None),
            address(1, "addr-01", Some("110"), None),
            address(2, "addr-02", Some("120"), None),
            address(2, "addr-03", Some("120"), Some("Apt 2")),
            address(4, "addr-04", None, None),
            address(5, "addr-05", Some("150"), None),
        ],
        row_group: 3,
    }
}

/// Six building footprints along Main St.
pub fn buildings() -> Table {
    let building = |i: usize, id: &'static str, props: Value| {
        let x = i as f64 * 0.4;
        row(id, rect(x, 0.1, x + 0.2, 0.3), props)
    };
    Table {
        path: "buildings.parquet",
        theme: "buildings",
        feature_type: "building",
        columns: vec![
            ("names", names()),
            ("sources", sources()),
            ("subtype", Ty::Text),
            ("class", Ty::Text),
            ("height", Ty::Float),
            ("num_floors", Ty::Int),
            ("roof_shape", Ty::Text),
            ("is_underground", Ty::Bool),
            ("has_parts", Ty::Bool),
            ("version", Ty::Int),
        ],
        rows: vec![
            building(
                0,
                "bldg-00",
                json!({
                    "names": {"primary": "Lattice Tower"}, "sources": source("OpenStreetMap"),
                    "subtype": "commercial", "class": "office", "height": 61.5,
                    "num_floors": 15, "roof_shape": "flat", "is_underground": false,
                    "has_parts": true, "version": 4,
                }),
            ),
            building(
                1,
                "bldg-01",
                json!({
                    "names": {"primary": "Main St Library"}, "sources": source("OpenStreetMap"),
                    "subtype": "civic", "class": "library", "height": 12.0, "num_floors": 2,
                    "roof_shape": "gabled", "is_underground": false, "has_parts": false,
                    "version": 2,
                }),
            ),
            building(
                2,
                "bldg-02",
                json!({
                    "sources": source("Microsoft ML Buildings"), "height": 7.2,
                    "is_underground": false, "has_parts": false, "version": 1,
                }),
            ),
            building(
                3,
                "bldg-03",
                json!({
                    "sources": source("OpenStreetMap"), "subtype": "residential",
                    "class": "apartments", "num_floors": 5, "is_underground": false,
                    "has_parts": false, "version": 1,
                }),
            ),
            building(
                4,
                "bldg-04",
                json!({
                    "names": {"primary": "Oak St Garage"}, "sources": source("OpenStreetMap"),
                    "subtype": "transportation", "class": "parking", "height": 3.0,
                    "is_underground": true, "has_parts": false, "version": 3,
                }),
            ),
            building(
                5,
                "bldg-05",
                json!({
                    "sources": source("Google Open Buildings"), "is_underground": false,
                    "has_parts": false, "version": 1,
                }),
            ),
        ],
        row_group: 4,
    }
}

fn hierarchy(chain: &[(&str, &str, &str)]) -> Value {
    json!([chain
        .iter()
        .map(|(id, subtype, name)| json!({"division_id": id, "subtype": subtype, "name": name}))
        .collect::<Vec<_>>()])
}

const COUNTRY: (&str, &str, &str) = ("div-country", "country", "Testland");
const REGION: (&str, &str, &str) = ("div-region", "region", "North Region");
const CITY: (&str, &str, &str) = ("div-city", "locality", "Rivertown");

/// `type=division`: a country, a region, two localities and a
/// neighbourhood, each with its label point; and a locality whose parent
/// region (`div-south`) is not in the file.
pub fn divisions() -> Table {
    let division = |chain: &[(&'static str, &str, &str)],
                    at: (f64, f64),
                    class: Option<&str>,
                    population: Option<i64>| {
        let (id, subtype, name) = *chain.last().unwrap();
        let parent = chain.len().checked_sub(2).map(|i| chain[i].0);
        row(
            id,
            point(at.0, at.1),
            json!({
                "names": {"primary": name},
                "subtype": subtype,
                "class": class,
                "country": "TL",
                "region": (subtype != "country").then_some("TL-NR"),
                "admin_level": match subtype { "country" => Some(0), "region" => Some(1), _ => None },
                "parent_division_id": parent,
                "hierarchies": hierarchy(chain),
                "population": population,
                "wikidata": (subtype == "country").then_some("Q0000"),
                "sources": source("OpenStreetMap"),
            }),
        )
    };
    Table {
        path: "divisions/type=division/part-00000.parquet",
        theme: "divisions",
        feature_type: "division",
        columns: vec![
            ("names", names()),
            ("subtype", Ty::Text),
            ("class", Ty::Text),
            ("country", Ty::Text),
            ("region", Ty::Text),
            ("admin_level", Ty::Int),
            ("parent_division_id", Ty::Text),
            (
                "hierarchies",
                list(list(Ty::Struct(vec![
                    ("division_id", Ty::Text),
                    ("subtype", Ty::Text),
                    ("name", Ty::Text),
                ]))),
            ),
            ("population", Ty::Int),
            ("wikidata", Ty::Text),
            ("sources", sources()),
        ],
        rows: vec![
            division(&[COUNTRY], (200.0, -20.0), None, Some(5_000_000)),
            division(&[COUNTRY, REGION], (150.0, 100.0), None, Some(900_000)),
            division(
                &[COUNTRY, REGION, CITY],
                (1.0, 0.5),
                Some("city"),
                Some(12_345),
            ),
            division(
                &[
                    COUNTRY,
                    REGION,
                    CITY,
                    ("div-old", "neighborhood", "Old Quarter"),
                ],
                (1.0, 0.0),
                None,
                None,
            ),
            division(
                &[COUNTRY, REGION, ("div-hill", "locality", "Hillside")],
                (60.0, 40.0),
                Some("village"),
                Some(310),
            ),
            division(
                &[
                    COUNTRY,
                    ("div-south", "region", "South Region"),
                    ("div-far", "locality", "Farpoint"),
                ],
                (120.0, -400.0),
                Some("town"),
                None,
            ),
        ],
        row_group: 4,
    }
}

/// `type=division_area`: the polygons. The country has two (its waters
/// first, then its land); Hillside and Farpoint have none.
pub fn division_areas() -> Table {
    let area = |id: &'static str,
                division: (&str, &str, &str),
                class: &str,
                corners: (f64, f64, f64, f64)| {
        let (division_id, subtype, name) = division;
        row(
            id,
            rect(corners.0, corners.1, corners.2, corners.3),
            json!({
                "names": {"primary": name},
                "subtype": subtype,
                "class": class,
                "country": "TL",
                "region": (subtype != "country").then_some("TL-NR"),
                "admin_level": match subtype { "country" => Some(0), "region" => Some(1), _ => None },
                "is_land": class == "land",
                "is_territorial": class == "maritime" || subtype != "country",
                "division_id": division_id,
            }),
        )
    };
    Table {
        path: "divisions/type=division_area/part-00000.parquet",
        theme: "divisions",
        feature_type: "division_area",
        columns: vec![
            ("names", names()),
            ("subtype", Ty::Text),
            ("class", Ty::Text),
            ("country", Ty::Text),
            ("region", Ty::Text),
            ("admin_level", Ty::Int),
            ("is_land", Ty::Bool),
            ("is_territorial", Ty::Bool),
            ("division_id", Ty::Text),
        ],
        rows: vec![
            area(
                "area-country-sea",
                COUNTRY,
                "maritime",
                (-1500.0, -1500.0, 1500.0, 1500.0),
            ),
            area(
                "area-country-land",
                COUNTRY,
                "land",
                (-1000.0, -1000.0, 1000.0, 1000.0),
            ),
            area(
                "area-region",
                REGION,
                "land",
                (-300.0, -100.0, 400.0, 500.0),
            ),
            area("area-city", CITY, "land", (-20.0, -20.0, 20.0, 20.0)),
            area(
                "area-old",
                ("div-old", "neighborhood", "Old Quarter"),
                "land",
                (-2.0, -2.0, 4.0, 3.0),
            ),
        ],
        row_group: 4,
    }
}

/// The connectors of the street network, by name. `c-gone` is the one
/// `seg-cut` names and no file contains.
pub const CONNECTORS: [(&str, f64, f64); 11] = [
    ("c1", 0.0, 0.0),
    ("c2", 1.0, 0.0),
    ("c3", 2.0, 0.0),
    ("c5", 0.0, 1.0),
    ("c6", 1.0, 1.0),
    ("c7", 2.0, 1.0),
    ("c9", 2.0, -1.0),
    ("c10", 0.0, -1.0),
    ("c11", -1.0, 2.0),
    ("c12", 3.0, 2.0),
    ("c13", 2.5, 1.0),
];

/// `type=connector`.
pub fn connectors() -> Table {
    Table {
        path: "transportation/type=connector/part-00000.parquet",
        theme: "transportation",
        feature_type: "connector",
        columns: vec![("version", Ty::Int)],
        rows: CONNECTORS
            .iter()
            .map(|(id, i, j)| row(id, point(*i, *j), json!({"version": 1})))
            .collect(),
        row_group: 4,
    }
}

/// `type=segment`: ten segments (see the README's drawing).
pub fn segments() -> Table {
    let between = || list(Ty::Float);
    let when = Ty::Struct(vec![
        ("during", Ty::Text),
        ("heading", Ty::Text),
        ("using", list(Ty::Text)),
        ("recognized", list(Ty::Text)),
        ("mode", list(Ty::Text)),
    ]);
    let ends = |from: &str, to: &str| json!([{"connector_id": from, "at": 0.0}, {"connector_id": to, "at": 1.0}]);
    let road = |class: &str, name: Option<&str>, connectors: Value| {
        json!({
            "names": name.map(|n| json!({"primary": n})),
            "subtype": "road",
            "class": class,
            "connectors": connectors,
        })
    };
    let with = |mut props: Value, extra: Value| {
        for (k, v) in extra.as_object().unwrap() {
            props[k] = v.clone();
        }
        props
    };
    Table {
        path: "transportation/type=segment/part-00000.parquet",
        theme: "transportation",
        feature_type: "segment",
        columns: vec![
            ("names", names()),
            ("subtype", Ty::Text),
            ("class", Ty::Text),
            (
                "connectors",
                list(Ty::Struct(vec![
                    ("connector_id", Ty::Text),
                    ("at", Ty::Float),
                ])),
            ),
            (
                "road_surface",
                list(Ty::Struct(vec![
                    ("value", Ty::Text),
                    ("between", between()),
                ])),
            ),
            (
                "road_flags",
                list(Ty::Struct(vec![
                    ("values", list(Ty::Text)),
                    ("between", between()),
                ])),
            ),
            (
                "access_restrictions",
                list(Ty::Struct(vec![
                    ("access_type", Ty::Text),
                    ("when", when),
                    ("between", between()),
                ])),
            ),
            (
                "speed_limits",
                list(Ty::Struct(vec![
                    (
                        "max_speed",
                        Ty::Struct(vec![("value", Ty::Int), ("unit", Ty::Text)]),
                    ),
                    ("between", between()),
                ])),
            ),
        ],
        rows: vec![
            // A two-way street.
            row(
                "seg-main",
                line(&[(0.0, 0.0), (1.0, 0.0)]),
                with(
                    road("residential", Some("Main St"), ends("c1", "c2")),
                    json!({"road_surface": [{"value": "paved"}]}),
                ),
            ),
            // A one-way street with a bike lane, posted at 30 mph.
            row(
                "seg-first",
                line(&[(1.0, 0.0), (2.0, 0.0)]),
                with(
                    road("secondary", Some("First Ave"), ends("c2", "c3")),
                    json!({
                        "access_restrictions": [
                            {"access_type": "denied", "when": {"heading": "backward"}},
                            {"access_type": "designated", "when": {"mode": ["bicycle"]}},
                        ],
                        "speed_limits": [{"max_speed": {"value": 30, "unit": "mph"}}],
                    }),
                ),
            ),
            // The top of a T: c6 is an interior connector.
            row(
                "seg-oak",
                line(&[(0.0, 1.0), (1.0, 1.0), (2.0, 1.0)]),
                with(
                    road(
                        "tertiary",
                        Some("Oak St"),
                        json!([
                            {"connector_id": "c5", "at": 0.0},
                            {"connector_id": "c6", "at": 0.5},
                            {"connector_id": "c7", "at": 1.0},
                        ]),
                    ),
                    json!({
                        "road_flags": [{"values": ["is_bridge"], "between": [0.5, 1.0]}],
                        "speed_limits": [{"max_speed": {"value": 40, "unit": "km/h"}}],
                    }),
                ),
            ),
            // Its stem.
            row(
                "seg-cross",
                line(&[(1.0, 0.0), (1.0, 1.0)]),
                road("residential", Some("Cross St"), ends("c2", "c6")),
            ),
            // A footway.
            row(
                "seg-walk",
                line(&[(2.0, 0.0), (2.0, 1.0)]),
                road("footway", None, ends("c3", "c7")),
            ),
            // The way round the block, for cars leaving First Ave.
            row(
                "seg-east",
                line(&[(2.0, 0.0), (2.0, -1.0)]),
                road("residential", Some("East St"), ends("c3", "c9")),
            ),
            row(
                "seg-south",
                line(&[(2.0, -1.0), (1.0, -1.0), (0.0, -1.0)]),
                road("residential", Some("South St"), ends("c9", "c10")),
            ),
            row(
                "seg-west",
                line(&[(0.0, -1.0), (0.0, 0.0)]),
                road("residential", Some("West St"), ends("c10", "c1")),
            ),
            // A light-rail line: not a road.
            row(
                "seg-rail",
                line(&[(-1.0, 2.0), (3.0, 2.0)]),
                json!({
                    "names": {"primary": "Lattice Line"},
                    "subtype": "rail",
                    "class": "light_rail",
                    "connectors": ends("c11", "c12"),
                }),
            ),
            // A street that runs off the extract: its last connector is
            // in no file.
            row(
                "seg-cut",
                line(&[(2.0, 1.0), (2.5, 1.0), (3.0, 1.0)]),
                road(
                    "residential",
                    Some("Oak St"),
                    json!([
                        {"connector_id": "c7", "at": 0.0},
                        {"connector_id": "c13", "at": 0.5},
                        {"connector_id": "c-gone", "at": 1.0},
                    ]),
                ),
            ),
        ],
        row_group: 4,
    }
}

/// Synthetic layers for the regional workflow, kept separate from legacy
/// files so that the original transport and POI tests remain independent.
fn regional() -> Vec<Table> {
    let Geometry::Polygon(mut forest) = rect(0., 0., 6., 6.) else {
        unreachable!()
    };
    let Geometry::Polygon(clearing) = rect(2., 2., 4., 4.) else {
        unreachable!()
    };
    forest.interiors_push(clearing.exterior().clone());
    let mut layers = vec![];
    for (path, feature_type, rows) in [
        (
            "regional/base/type=infrastructure/data.parquet",
            "infrastructure",
            vec![
                row(
                    "wall",
                    line(&[(1., 1.), (5., 1.)]),
                    json!({"class":"retaining_wall","subtype":"barrier"}),
                ),
                row(
                    "lift",
                    point(3., 3.),
                    json!({"class":"lift_station","subtype":"aerialway"}),
                ),
            ],
        ),
        (
            "regional/base/type=water/data.parquet",
            "water",
            vec![row(
                "stream",
                line(&[(0., 4.), (6., 4.)]),
                json!({"class":"stream","subtype":"river"}),
            )],
        ),
        (
            "regional/base/type=land_cover/data.parquet",
            "land_cover",
            vec![row(
                "forest",
                Geometry::Polygon(forest),
                json!({"class":"forest","subtype":"trees"}),
            )],
        ),
        (
            "regional/base/type=land_use/data.parquet",
            "land_use",
            vec![row(
                "parking",
                rect(2., 2., 4., 4.),
                json!({"class":"parking","subtype":"transportation"}),
            )],
        ),
        (
            "regional/base/type=land/data.parquet",
            "land",
            vec![row(
                "stone",
                rect(6., 6., 7., 7.),
                json!({"class":"rock","subtype":"bare"}),
            )],
        ),
    ] {
        layers.push(Table {
            path,
            feature_type,
            theme: "base",
            columns: vec![("class", Ty::Text), ("subtype", Ty::Text)],
            rows,
            row_group: 1,
        });
    }
    let mut parents = buildings();
    parents.path = "regional/buildings/type=building/data.parquet";
    parents.rows.truncate(2);
    let mut revised = parents.clone();
    revised.path = "regional/revised/type=building/data.parquet";
    revised.rows[0].props["version"] = json!(5);
    revised.rows[0].props["height"] = json!(62.5);
    revised.rows[0].geometry = rect(0., 0.1, 0.21, 0.3);
    let parts = Table {
        path: "regional/buildings/type=building_part/data.parquet",
        theme: "buildings",
        feature_type: "building_part",
        columns: vec![
            ("building_id", Ty::Text),
            ("height", Ty::Float),
            ("min_height", Ty::Float),
            ("num_floors", Ty::Int),
            ("roof_shape", Ty::Text),
            ("roof_material", Ty::Text),
            ("facade_material", Ty::Text),
        ],
        rows: vec![
            row(
                "wing",
                rect(0., 0.1, 0.1, 0.3),
                json!({"building_id":"bldg-00","height":61.5,"min_height":0.0,"num_floors":15,"roof_shape":"flat","roof_material":"tile"}),
            ),
            row(
                "porch",
                rect(0.1, 0.1, 0.2, 0.3),
                json!({"building_id":"bldg-00","height":5.0,"min_height":2.5,"facade_material":"wood"}),
            ),
            row(
                "orphan",
                rect(0.42, 0.1, 0.6, 0.3),
                json!({"building_id":"unavailable"}),
            ),
        ],
        row_group: 1,
    };
    let mut place = places().remove(0);
    place.path = "regional/places/data.parquet";
    place.rows.truncate(1);
    place.rows[0].props["sources"] =
        json!([{"dataset":"A","record_id":"x"},{"dataset":"B","record_id":"y"}]);
    place.rows[0].props["operating_status"] = Value::Null;
    let mut streets = segments();
    streets.path = "regional/transportation/type=segment/data.parquet";
    streets.columns.extend([
        (
            "width_rules",
            list(Ty::Struct(vec![
                ("value", Ty::Float),
                ("between", list(Ty::Float)),
            ])),
        ),
        (
            "level_rules",
            list(Ty::Struct(vec![
                ("value", Ty::Int),
                ("between", list(Ty::Float)),
            ])),
        ),
    ]);
    if let Some((_, Ty::List(ty))) = streets
        .columns
        .iter_mut()
        .find(|(key, _)| *key == "speed_limits")
    {
        if let Ty::Struct(cols) = ty.as_mut() {
            cols.push((
                "when",
                Ty::Struct(vec![("heading", Ty::Text), ("during", Ty::Text)]),
            ));
        }
    }
    let road = &mut streets.rows[2].props;
    road["road_surface"] =
        json!([{"value":"paved","between":[0.0,0.6]},{"value":"gravel","between":[0.6,1.0]}]);
    road["road_flags"] = json!([{"values":["is_bridge"],"between":[0.06,0.07]}]);
    road["width_rules"] = json!([{"value":5.5,"between":[0.375,0.625]}]);
    road["level_rules"] = json!([{"value":1,"between":[0.06,0.07]}]);
    road["speed_limits"] = json!([{"max_speed":{"value":30,"unit":"km/h"},"when":{"heading":"forward","during":"snow"}}]);
    let mut nodes = connectors();
    nodes.path = "regional/transportation/type=connector/data.parquet";
    layers.extend([parents, parts, revised, place, streets, nodes]);
    layers
}

/// Every fixture file.
pub fn all() -> Vec<Table> {
    let mut tables = places();
    tables.extend(regional());
    tables.extend([
        addresses(),
        buildings(),
        divisions(),
        division_areas(),
        connectors(),
        segments(),
    ]);
    tables
}

/// Write every fixture file under `root`.
pub fn write_all(root: &Path) {
    for table in all() {
        table.write(root);
    }
}
