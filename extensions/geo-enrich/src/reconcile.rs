//! A partition is staged in memory and published by one host statement.
//! Keep a bounded canonical snapshot for comparing the next generation.
use super::*;
use statements::derived;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Scope {
    owner: String,
    operation: String,
    partition: String,
    version: String,
    datasets: BTreeMap<String, String>,
    parameters: String,
    #[serde(default)]
    dependencies: BTreeSet<String>,
    expected_revision: u64,
    complete: bool,
    from_count: usize,
    to_count: usize,
    #[serde(default)]
    fact_count: Option<usize>,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Fact {
    pub from: String,
    pub to: String,
    pub predicate: String,
    #[serde(default)]
    pub occurrence: String,
    #[serde(default)]
    pub evidence: Value,
}

pub(super) fn parse(raw: &str) -> Result<Scope, String> {
    let s: Scope = serde_json::from_str(raw).map_err(|e| format!("--scope: {e}"))?;
    if !s.complete
        || s.datasets.is_empty()
        || [
            &s.owner,
            &s.operation,
            &s.partition,
            &s.version,
            &s.parameters,
        ]
        .into_iter()
        .chain(s.datasets.keys())
        .chain(s.datasets.values())
        .any(|k| k.trim().is_empty())
    {
        return Err("a scope requires complete=true, owner, operation, partition, version, datasets and parameters".into());
    }
    Ok(s)
}
fn verify(session: &mut impl Session, label: &str, keys: BTreeSet<&str>) -> Result<(), String> {
    let stmt = derived::endpoints(label).map_err(|e| e.to_string())?;
    let keys: Vec<_> = keys.into_iter().collect();
    for batch in keys.chunks(256) {
        let mut seen = BTreeSet::new();
        for row in session.read_rows(&stmt, json!({"keys":batch}))? {
            let key = row["key"].as_str().ok_or("invalid endpoint key")?;
            if !seen.insert(key.to_owned()) {
                return Err(format!("duplicate :{label} endpoint {key}"));
            }
        }
        if seen.len() != batch.len() {
            return Err(format!("missing :{label} endpoint in staged assertions"));
        }
    }
    Ok(())
}

pub(super) fn supplied(
    session: &mut impl Session,
    opts: &Opts,
    e: &Envelope,
) -> Result<(String, Vec<String>), String> {
    let scope = parse(&e.scope)?;
    let facts: Vec<Fact> = serde_json::from_str(&e.facts).map_err(|e| format!("--facts: {e}"))?;
    if scope.fact_count != Some(facts.len()) {
        return Err("scope.factCount must equal the complete supplied fact count".into());
    }
    let from = facts
        .iter()
        .map(|f| f.from.as_str())
        .collect::<BTreeSet<_>>();
    let to = facts.iter().map(|f| f.to.as_str()).collect::<BTreeSet<_>>();
    let counts = (from.len(), to.len());
    publish(session, opts, scope, facts, counts, true)
}

pub(super) fn publish(
    session: &mut impl Session,
    opts: &Opts,
    s: Scope,
    facts: Vec<Fact>,
    counts: (usize, usize),
    supplied: bool,
) -> Result<(String, Vec<String>), String> {
    if counts != (s.from_count, s.to_count) || s.fact_count.is_some_and(|n| n != facts.len()) {
        return Err(
            "incomplete partition: observed input or fact counts differ from the scope".into(),
        );
    }
    // Labels can also come from hand-authored stores without key indexes.
    verify(
        session,
        &opts.from,
        facts.iter().map(|f| f.from.as_str()).collect(),
    )?;
    verify(
        session,
        &opts.to,
        facts.iter().map(|f| f.to.as_str()).collect(),
    )?;
    let scope = json!([s.owner, s.operation, s.partition]).to_string();
    if s.dependencies.contains(&scope) {
        return Err("scope cannot depend on itself".into());
    }
    let stored = session.read_rows(derived::STATE, json!({"scope":scope}))?;
    if stored.len() > 1 {
        return Err("multiple derivation records for one scope".into());
    }
    let revision = stored
        .first()
        .and_then(|v| v["revision"].as_u64())
        .unwrap_or(0);
    if s.expected_revision != revision {
        return Err(format!(
            "stale writer: expected revision {}, current {revision}",
            s.expected_revision
        ));
    }
    let predicate = if supplied {
        "facts".to_owned()
    } else {
        opts.mode.name()
    };
    let mut descriptor = json!({"scope":s,"from":opts.from,"to":opts.to,"predicate":predicate,
        "type":opts.rel_type,"geometry":opts.geometry,"props":opts.props,"fromWhere":opts.from_where,"toWhere":opts.to_where,
        "bbox":opts.bbox,"directed":opts.directed,"toleranceM":opts.tolerance_m});
    descriptor["scope"]
        .as_object_mut()
        .unwrap()
        .remove("expectedRevision");
    let descriptor = descriptor.to_string();
    let old: BTreeMap<String, Fact> = match stored.first() {
        Some(row) => {
            serde_json::from_str(row["facts"].as_str().ok_or("missing derivation snapshot")?)
                .map_err(|e| e.to_string())?
        }
        None => BTreeMap::new(),
    };
    // Deleting and recreating a feature can remove an assertion while
    // leaving its key in the snapshot. Repair it on the next refresh.
    let mut live = BTreeSet::new();
    if !old.is_empty() {
        for row in session.read_rows(derived::LIVE, json!({"scope":scope}))? {
            let key = row["key"].as_str().ok_or("invalid managed assertion")?;
            if !live.insert(key.to_owned()) {
                return Err("duplicate managed assertion".into());
            }
        }
    }
    let mut new = BTreeMap::new();
    for f in facts {
        if [&f.from, &f.to, &f.predicate].iter().any(|v| v.is_empty()) {
            return Err("empty fact identity".into());
        }
        let key = json!([
            scope,
            opts.from,
            f.from,
            opts.to,
            f.to,
            f.predicate,
            f.occurrence
        ])
        .to_string();
        if new.insert(key, f).is_some() {
            return Err("duplicate assertion, supply a distinct occurrence".into());
        }
    }
    let removed: Vec<_> = old.keys().filter(|k| !new.contains_key(*k)).collect();
    let mut affected = BTreeSet::new();
    let mut upserts = Vec::new();
    let mut updated = 0;
    let metadata = stored
        .first()
        .is_none_or(|r| r["descriptor"] != descriptor || r["stale"] == true);
    for (k, f) in &new {
        if old.get(k) != Some(f) || !live.contains(k) {
            updated += usize::from(live.contains(k));
            upserts.push(
                json!({"key":k,"from":f.from,"to":f.to,"predicate":f.predicate,
                "occurrence":f.occurrence,"evidence":f.evidence.to_string()}),
            );
        } else if !metadata {
            continue;
        }
        affected.extend([&f.from, &f.to]);
    }
    for key in &removed {
        let f = &old[*key];
        affected.extend([&f.from, &f.to]);
    }
    let changed = metadata || !removed.is_empty() || !upserts.is_empty();
    let next = revision + u64::from(changed);
    let dependents = if changed {
        session.read_rows(derived::DEPENDENTS, json!({"scope":scope}))?
    } else {
        vec![]
    };
    let diff = json!({"scope":scope,"previous":revision,"revision":next,"added":upserts.len()-updated,
        "updated":updated,"removed":removed.len(),"metadataChanged":metadata,"affectedKeys":affected,
        "staleScopes":dependents.iter().map(|v|&v["key"]).collect::<Vec<_>>()});
    let row = json!({"scope":scope,"previous":revision,"revision":next,"descriptor":descriptor,
        "dependencies":s.dependencies,"facts":json!(new).to_string(),"removed":removed,"upserts":upserts});
    if row.to_string().len() > 512 * 1024 {
        return Err("partition exceeds 512 KiB; rebuild in smaller complete partitions".into());
    }
    if changed && !opts.dry_run {
        let statement = derived::publish(&opts.from, &opts.to).map_err(|e| e.to_string())?;
        let report = session.write("publish", &statement, std::iter::once(row))?;
        if report.complete() && report.counts.properties_set == 0 {
            return Err("stale writer: partition changed before publication".into());
        }
    }
    session.run().detail("diff", diff);
    Ok((
        format!("partition {scope}, revision {revision} → {next}"),
        vec![],
    ))
}
