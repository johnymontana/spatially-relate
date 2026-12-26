//! Small current-state XML extracts enter the exact same multi-pass
//! pipeline as PBF. Keep a separate bound on this in-memory conversion.
use crate::encoding::{Member, MemberKind, Node, Osm, Way};
use std::collections::HashSet;
use xml::attribute::OwnedAttribute;
use xml::reader::{ParserConfig, XmlEvent};

pub const MAX_BYTES: usize = 8 * 1024 * 1024;

fn attr<'a>(attrs: &'a [OwnedAttribute], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|a| a.name.local_name == key)
        .map(|a| a.value.as_str())
}
fn identifier(attrs: &[OwnedAttribute], key: &str) -> Option<i64> {
    attr(attrs, key)?.parse().ok().filter(|i| *i > 0)
}
fn parse(bytes: &[u8]) -> Option<Osm> {
    let xml = std::str::from_utf8(bytes).ok()?;
    if xml.contains("<!DOCTYPE") {
        return None;
    }
    let mut osm = Osm::default();
    let mut seen = HashSet::new();
    let mut stack = Vec::<String>::new();
    for event in ParserConfig::new()
        .allow_multiple_root_elements(false)
        .create_reader(bytes)
    {
        match event.ok()? {
            XmlEvent::StartElement {
                name,
                attributes: a,
                ..
            } => {
                let tag = name.local_name;
                let parent = stack.last().map(String::as_str);
                match (parent, tag.as_str()) {
                    (None, "osm") if attr(&a, "version") == Some("0.6") => {}
                    (Some("osm"), "bounds" | "note" | "meta") => {}
                    (Some("osm"), kind @ ("node" | "way" | "relation")) => {
                        let id = identifier(&a, "id")?;
                        if !seen.insert((tag.clone(), id))
                            || attr(&a, "visible") == Some("false")
                            || attr(&a, "action").is_some()
                        {
                            return None;
                        }
                        let tags = vec![];
                        match kind {
                            "node" => {
                                let lon: f64 = attr(&a, "lon")?.parse().ok()?;
                                let lat: f64 = attr(&a, "lat")?.parse().ok()?;
                                if !(-180.0..=180.0).contains(&lon)
                                    || !(-90.0..=90.0).contains(&lat)
                                {
                                    return None;
                                }
                                osm.nodes.push(Node { id, lon, lat, tags });
                            }
                            "way" => osm.ways.push(Way {
                                id,
                                refs: vec![],
                                tags,
                            }),
                            _ => osm.relations.push(crate::encoding::Relation {
                                id,
                                members: vec![],
                                tags,
                            }),
                        }
                    }
                    (Some("way"), "nd") => osm.ways.last_mut()?.refs.push(identifier(&a, "ref")?),
                    (Some("relation"), "member") => {
                        let kind = match attr(&a, "type")? {
                            "node" => MemberKind::Node,
                            "way" => MemberKind::Way,
                            "relation" => MemberKind::Relation,
                            _ => return None,
                        };
                        osm.relations.last_mut()?.members.push(Member {
                            kind,
                            id: identifier(&a, "ref")?,
                            role: attr(&a, "role").unwrap_or("").into(),
                        });
                    }
                    (Some(kind), "tag") => {
                        let t = match kind {
                            "node" => &mut osm.nodes.last_mut()?.tags,
                            "way" => &mut osm.ways.last_mut()?.tags,
                            "relation" => &mut osm.relations.last_mut()?.tags,
                            _ => return None,
                        };
                        let key = attr(&a, "k")?;
                        if key.is_empty() {
                            return None;
                        }
                        t.push((key.into(), attr(&a, "v")?.into()));
                    }
                    _ => return None,
                }
                stack.push(tag);
            }
            XmlEvent::EndElement { .. } => {
                stack.pop()?;
            }
            XmlEvent::Characters(_) | XmlEvent::CData(_)
                if !stack.last().is_some_and(|s| s == "note") =>
            {
                return None
            }
            _ => {}
        }
    }
    Some(osm)
}

pub fn normalize(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let start = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    if !start.trim_ascii_start().starts_with(b"<") {
        return Ok(bytes);
    }
    if bytes.len() > MAX_BYTES {
        return Err("OSM XML exceeds 8 MiB".into());
    }
    let osm = parse(&bytes).ok_or("expected a current OSM 0.6 XML extract")?;
    Ok(osm.to_pbf())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_independently_encoded_quay() {
        let bytes = include_bytes!("../../../fixtures/osm/quay.osm");
        let pbf = include_bytes!("../../../fixtures/osm/quay.osm.pbf");
        assert_eq!(normalize(bytes.to_vec()).unwrap(), pbf);
        let mut input = crate::pbf::Pbf::open(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/osm/quay.osm"
        )))
        .unwrap();
        let mut ways = 0;
        input
            .scan(crate::pbf::WAYS, |block| {
                ways += block.groups().map(|g| g.ways().count()).sum::<usize>();
                Ok(crate::pbf::Flow::Continue)
            })
            .unwrap();
        assert_eq!(ways, 3);
    }
    #[test]
    fn rejects_changes_duplicates_doctypes_and_oversize() {
        for s in [
            "<osmChange/>",
            "<osm version='0.6'><node id='1' lat='91' lon='0'/></osm>",
            "<osm version='0.6'><way id='1'/><way id='1'/></osm>",
            "<!DOCTYPE osm><osm version='0.6'/>",
            "<osm version='0.6'/><osm version='0.6'/>",
        ] {
            assert!(normalize(s.as_bytes().to_vec()).is_err());
        }
        assert!(normalize(vec![b'<'; MAX_BYTES + 1]).is_err());
    }
}
