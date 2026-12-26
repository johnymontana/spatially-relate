//! Local, single-client training harness. The parent supplies a verified
//! read-only graph projection before attaching the one-byte request stream.
use geo::Coord;
use relate_geo::network::{ArcInput, Network};
use serde::Deserialize;
use serde_json::json;
use std::io::{self, BufRead, Read, Write};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    visits: Vec<String>,
    nodes: Vec<(String, f64, f64)>,
    roads: Vec<(String, String, String, f64)>,
}

impl Snapshot {
    fn build(&self, closed: bool) -> Network {
        let nodes = self
            .nodes
            .iter()
            .map(|(key, x, y)| (key.clone(), Coord { x: *x, y: *y }));
        let arcs = self
            .roads
            .iter()
            .filter(|(k, _, _, _)| !closed || !k.starts_with("road/0/"))
            .map(|(key, from, to, m)| ArcInput {
                from: from.clone(),
                to: to.clone(),
                key: Some(key.clone()),
                cost: *m,
                length_m: *m,
                geom: None,
            });
        Network::build(nodes, arcs)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = io::stdin().lock();
    let mut header = String::new();
    input.by_ref().take(4096).read_line(&mut header)?;
    if !header.ends_with('\n') {
        return Err("oversize or incomplete header".into());
    }
    let snap: Snapshot = serde_json::from_str(&header)?;
    if snap.nodes.len() != 3
        || snap.roads.len() != 4
        || snap.visits != ["long", "shared"]
        || snap.roads.iter().any(|r| r.3 <= 0.0)
    {
        return Err("unexpected topology".into());
    }
    let open = snap.build(false);
    let closed = snap.build(true);
    let mut out = io::stdout().lock();
    writeln!(out, "{}", json!({"visits":snap.visits}))?;
    out.flush()?;
    for op in input.bytes() {
        let (net, a, b) = match op? {
            b'D' => (&open, "a", "b"),
            b'B' => (&closed, "a", "b"),
            b'R' => (&closed, "b", "a"),
            _ => return Err("unsupported operation".into()),
        };
        let path = net.shortest_path(net.node(a).ok_or("start")?, net.node(b).ok_or("end")?, None);
        let result = path.map(|p| {
            let edges: Vec<_> = p.arcs.iter().map(|i| net.arc(*i).key.as_deref()).collect();
            json!({"m":p.cost,"edges":edges})
        });
        writeln!(out, "{}", json!(result))?;
        out.flush()?;
    }
    Ok(())
}
