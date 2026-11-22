//! Test support shared by the packages: the manifest/envelope agreement
//! check. A flag declared in `extension.json` that no code reads, or an
//! envelope field no flag feeds, is how inert flags shipped.

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};

/// The envelope a host would send for a bare invocation: every manifest
/// flag at its default (no positional).
pub fn default_envelope(manifest: &str) -> Value {
    let manifest: Value = serde_json::from_str(manifest).expect("the manifest is JSON");
    let mut obj = Map::new();
    for flag in manifest["flags"].as_array().expect("manifest flags") {
        let name = flag["name"].as_str().expect("flag name").to_string();
        obj.insert(name, flag["default"].clone());
    }
    Value::Object(obj)
}

/// Assert that the manifest's flag table and the envelope struct name
/// exactly the same flags. `E` must be `#[serde(deny_unknown_fields)]`
/// and derive `Serialize`:
///
/// - decoding the manifest's defaults proves every declared flag has an
///   envelope field (an unknown field is a decode error);
/// - re-encoding proves every envelope field is a declared flag (or the
///   positional).
///
/// Every manifest must also declare the shared `json` flag and
/// `"commit": "per-batch"`.
pub fn assert_manifest_matches_envelope<E: DeserializeOwned + Serialize>(manifest: &str) {
    let parsed: Value = serde_json::from_str(manifest).expect("the manifest is JSON");
    assert_eq!(
        parsed["commit"], "per-batch",
        "every spatially-relate package commits per-batch"
    );
    let defaults = default_envelope(manifest);
    let declared: Vec<String> = defaults.as_object().unwrap().keys().cloned().collect();
    assert!(
        declared.iter().any(|f| f == "json"),
        "the manifest must declare the shared boolean flag `json`"
    );
    let envelope: E = serde_json::from_value(defaults).unwrap_or_else(|e| {
        panic!("a manifest flag has no envelope field (or the wrong type): {e}")
    });
    let encoded = serde_json::to_value(&envelope).expect("the envelope serializes");
    let positional = parsed
        .get("positional")
        .and_then(|p| p.get("name"))
        .and_then(Value::as_str);
    for field in encoded
        .as_object()
        .expect("the envelope is an object")
        .keys()
    {
        assert!(
            declared.contains(field) || Some(field.as_str()) == positional,
            "the envelope field `{field}` is not a flag in the manifest"
        );
    }
}
