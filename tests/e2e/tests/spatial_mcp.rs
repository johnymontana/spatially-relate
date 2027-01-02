//! A real stdio client, MCP adapter, Relate host and installed commands.
use e2e::{workspace_root, Env};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn exchange(env: &Env, messages: &str, extra: &[&str]) -> Vec<Value> {
    let mut proc = Command::new("python3")
        .current_dir(workspace_root())
        .arg("mcp/server.py")
        .arg("--database")
        .arg(env.store("lab"))
        .args(extra)
        .env("XDG_CONFIG_HOME", env.xdg())
        .env("RELATE_BIN", e2e::relate_bin().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    proc.stdin
        .take()
        .unwrap()
        .write_all(messages.as_bytes())
        .unwrap();
    let out = proc.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn response(all: &[Value], id: i64) -> &Value {
    let msg = all
        .iter()
        .find(|m| m["id"] == id)
        .unwrap_or_else(|| panic!("no reply for {id}"));
    assert!(msg["error"].is_null(), "{msg}");
    &msg["result"]
}

fn success(all: &[Value], id: i64) -> &Value {
    let result = response(all, id);
    assert_eq!(result["isError"], false, "call {id}: {result}");
    let summary = &result["structuredContent"];
    assert_eq!(
        *summary,
        serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap()
    );
    summary
}

#[test]
fn read_only_analysis_and_routing_reject_host_and_path_overrides() {
    let Some(env) = Env::new() else { return };
    env.install("geo-analyze");
    env.install("geo-route");
    env.install("geo-describe");
    env.install("geo-enrich");
    let db = env.store("lab");
    env.query(
        &db,
        include_str!("../../../examples/routing/network.cypher"),
    );
    env.query(&db,"CREATE (:A {key:'left',frame:'Lab',geom:'POLYGON((0 0,10 0,10 10,0 10,0 0))'}),(:B {key:'right',frame:'Lab',geom:'POLYGON((2 0,12 0,12 10,2 10,2 0))'})");
    let before = env.totals(&db);
    let mut lines = include_str!("../../../examples/mcp/analysis.jsonl").to_string();
    lines.push_str("{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\"}\n");
    for (id, name, args) in [
        (
            4,
            "geo-analyze",
            json!({"operation":"points","request":serde_json::from_str::<Value>(include_str!("../../../examples/terrain/native/points.json")).unwrap()}),
        ),
        (
            5,
            "geo-route",
            json!({"mode":"waypoints","profile":"drive","snap-mode":"edge","request":{"stops":["a",[250,0],"b"]}}),
        ),
        (
            6,
            "geo-analyze",
            json!({"operation":"overlay","request":serde_json::from_str::<Value>(include_str!("../../../fixtures/terrain/overlay.json")).unwrap()}),
        ),
        (
            7,
            "geo-analyze",
            json!({"operation":"corridor","request":"@/tmp/someone-elses-file"}),
        ),
        (
            8,
            "geo-route",
            json!({"mode":"match-track","request":{"track":"@missing"}}),
        ),
        (
            9,
            "geo-route",
            json!({"mode":"waypoints","out":"file","request":{}}),
        ),
        (
            10,
            "geo-analyze",
            json!({"operation":"feature-page","database":"other","request":{}}),
        ),
        (
            11,
            "geo-enrich",
            json!({"from":"Place","to":"Building","predicate":"dwithin"}),
        ),
        (
            12,
            "geo-route",
            json!({"mode":"waypoints","node-label":"--out","request":{}}),
        ),
        (13, "geo-import", json!({"source":"/tmp/other"})),
        (
            14,
            "geo-analyze",
            json!({"operation":"points","request":serde_json::from_str::<Value>(include_str!("../../../examples/terrain/native/points.json")).unwrap()}),
        ),
        (15, "geo-describe", json!({"runs":-1})),
        (
            17,
            "geo-analyze",
            json!({"operation":"difference","request":serde_json::from_str::<Value>(include_str!("../../../examples/geometry/difference.json")).unwrap()}),
        ),
        (
            16,
            "geo-enrich",
            json!({"from":"A","to":"B","from-limit":1,"distance-m":5}),
        ),
    ] {
        lines += &format!(
            "{}\n",
            json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":args}})
        );
    }
    lines.push_str("{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":14}}\n");
    let all = exchange(&env, &lines, &[]);
    assert_eq!(response(&all, 1)["protocolVersion"], "2025-06-18");
    assert_eq!(success(&all, 2)["details"]["result"]["lengthM"], 3.);
    assert!(all
        .iter()
        .any(|m| m["method"] == "notifications/progress" && m["params"]["progressToken"] == "abc"));
    let tools = response(&all, 3)["tools"].as_array().unwrap();
    assert!(
        tools.len() >= 4
            && tools
                .iter()
                .all(|t| t["annotations"]["readOnlyHint"] == true)
    );
    assert_eq!(success(&all, 4)["details"]["result"]["values"][0], 3.);
    assert_eq!(
        success(&all, 5)["details"]["diagnostics"]["turnRestrictions"],
        "ignored"
    );
    assert_eq!(success(&all, 5)["details"]["result"]["lengthM"], 1000.);
    assert!(!success(&all, 6)["details"]["result"]
        .as_array()
        .unwrap()
        .is_empty());
    for id in 7..=14 {
        assert_eq!(response(&all, id)["isError"], true, "{id}");
    }
    assert!(response(&all, 14)["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("cancelled"));
    assert_eq!(response(&all, 15)["isError"], true);
    assert_eq!(
        success(&all, 17)["details"]["result"]["results"][1]["parts"][0]["areaM2"],
        80.
    );
    assert_eq!(
        success(&all, 16)["details"]["matches"][0]["outcome"],
        "unique"
    );
    assert_eq!(env.totals(&db), before);
}

#[test]
fn roadside_script_plans_imports_and_returns_one_geometry_per_building() {
    let Some(env) = Env::new() else { return };
    for name in [
        "geo-analyze",
        "geo-import",
        "overture-to-graph",
        "geo-enrich",
    ] {
        env.install(name);
    }
    let bindings = [
        "--source",
        "sections=examples/roadside/public/sections.geojson",
        "--source",
        "buildings=examples/roadside/public/buildings.parquet",
    ];
    let script = include_str!("../../../examples/mcp/roadside.jsonl");
    let denied = exchange(&env, script, &bindings);
    for id in [3, 4] {
        assert_eq!(success(&denied, id)["recorded"], false);
    }
    for id in [5, 6, 7] {
        assert_eq!(response(&denied, id)["isError"], true);
    }
    assert_eq!(env.totals(&env.store("lab")).nodes, 0);
    let mut args = bindings.to_vec();
    args.extend(["--allow-import", "sections=Section"]);
    let wrong_label = exchange(&env, &script.replace("\"Section\"", "\"Building\""), &args);
    assert_eq!(response(&wrong_label, 5)["isError"], true);
    let wrong_source = exchange(
        &env,
        &script.replace("\"sections\"", "\"buildings\""),
        &args,
    );
    assert_eq!(response(&wrong_source, 5)["isError"], true);
    assert_eq!(env.totals(&env.store("lab")).nodes, 0);
    let scoped = exchange(&env, script, &args);
    assert_eq!(success(&scoped, 5)["recorded"], true);
    for id in [6, 7] {
        assert_eq!(response(&scoped, id)["isError"], true);
    }
    let mut args = bindings.to_vec();
    args.push("--allow-writes");
    let all = exchange(&env, script, &args);
    for id in [3, 4] {
        assert!(success(&all, id)["details"]["plan"].is_object());
    }
    for id in [5, 6, 7] {
        assert_eq!(success(&all, id)["recorded"], true);
    }
    let page = &success(&all, 8)["details"]["result"];
    assert_eq!(page["keys"], json!(["long", "shared"]));
    assert_eq!(page["targets"], json!([0, 0, 1, 1]));
}

#[test]
fn circumpolar_joins_match_the_command() {
    let Some(env) = Env::new() else { return };
    env.install("geo-import");
    env.install("geo-enrich");
    let mcp = env.store("lab");
    let cli = env.store("cli");
    for store in [&mcp, &cli] {
        env.run_checked(
            "geo-import",
            store,
            &[
                &e2e::fixture("circumpolar.csv"),
                "--label",
                "Area",
                "--key",
                "id",
                "--strict",
            ],
        );
    }

    // MCP has no side filters. Join the entire fixture on both stores.
    let mut lines = String::from(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}
{"jsonrpc":"2.0","method":"notifications/initialized"}
"#,
    );
    for (id, predicate) in [(2, "touches"), (3, "within")] {
        let mut flags = vec!["--from", "Area", "--to", "Area", "--predicate", predicate];
        let mut args = json!({"from":"Area","to":"Area","predicate":predicate});
        if predicate == "touches" {
            flags.extend(["--props", "sharedBoundaryM"]);
            args["props"] = json!(["sharedBoundaryM"]);
        }
        env.run_checked("geo-enrich", &cli, &flags);
        lines += &format!(
            "{}\n",
            json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"geo-enrich","arguments":args}})
        );
    }
    let all = exchange(&env, &lines, &["--allow-writes"]);
    for id in [2, 3] {
        assert_eq!(success(&all, id)["recorded"], true);
    }

    let touches = "MATCH (a:Area)-[r:TOUCHES]->(b:Area) RETURN a.key AS a, b.key AS b, \
                   r.sharedBoundaryM AS m ORDER BY a.key, b.key";
    let within = "MATCH (a:Area)-[:WITHIN]->(b:Area) RETURN a.key AS a, b.key AS b \
                  ORDER BY a.key, b.key";
    let pairs = env.query(&cli, touches);
    assert!(pairs.as_array().unwrap().iter().any(|row| {
        row["a"] == "boreal" && row["b"] == "siberia" && row["m"].as_f64().is_some_and(|m| m > 0.)
    }));
    assert_eq!(env.query(&mcp, touches), pairs);
    let pairs = env.query(&cli, within);
    assert!(pairs
        .as_array()
        .unwrap()
        .contains(&json!({"a":"cap","b":"arctic"})));
    assert_eq!(env.query(&mcp, within), pairs);
}

#[test]
fn a_pinned_release_alias_only_applies_to_overture() {
    let Some(env) = Env::new() else { return };
    env.install("overture-to-graph");
    let all = exchange(
        &env,
        concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\"}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"overture-to-graph","arguments":{"source":"atlas","theme":"buildings"}}}"#,
            "\n"
        ),
        &["--release-source", "atlas=2026-12-16.0"],
    );
    let tools = response(&all, 2)["tools"].as_array().unwrap();
    let overture = tools
        .iter()
        .find(|t| t["name"] == "overture-to-graph")
        .unwrap();
    assert_eq!(overture["annotations"]["openWorldHint"], true);
    assert_eq!(
        overture["inputSchema"]["properties"]["source"]["enum"],
        json!(["atlas"])
    );
    assert!(tools.iter().all(|t| t["name"] != "geo-import"));
    // An unbounded remote request fails before the first network request.
    assert_eq!(response(&all, 3)["isError"], true);
    assert!(response(&all, 3)["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("--bbox"));
    assert_eq!(env.totals(&env.store("lab")).nodes, 0);
}
