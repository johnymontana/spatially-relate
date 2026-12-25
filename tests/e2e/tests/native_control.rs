use e2e::{fixture, workspace_root, Env};
use serde_json::{json, Value};

#[test]
fn local_plans_and_batch_boundaries() {
    let Some(env) = Env::new() else { return };
    let db = env.store("bounded");
    let feed = env.path("transit");
    std::fs::create_dir(&feed).unwrap();
    std::fs::write(
        feed.join("stops.txt"),
        "stop_id,stop_name,stop_lat,stop_lon\ns1,Park,45,-122\n",
    )
    .unwrap();
    let file = workspace_root().join("examples/roadside/public/sections.geojson");
    let path = file.to_str().unwrap();
    for (name, source) in [
        ("geo-import", path.to_owned()),
        ("osm-to-graph", fixture("osm/contract.osm.pbf")),
        ("gtfs-to-graph", feed.display().to_string()),
    ] {
        env.install(name);
        let plan = env.run_json(name, &db, &[&source, "--plan"]);
        assert_eq!(plan["recorded"], false);
        assert!(
            plan["details"]["plan"]["uploadBytes"].as_u64().unwrap() > 0,
            "{plan}"
        );
        for opt in ["--max-transfer-bytes", "--max-decoded-bytes"] {
            let out = env.run_raw(name, &db, &[&source, "--plan", opt, "1"], &[]);
            assert!(!out.status.success());
            assert!(String::from_utf8_lossy(&out.stderr).contains(opt));
        }
    }
    assert_eq!(env.totals(&db).nodes, 0);
    let refused = env.run_raw(
        "geo-import",
        &db,
        &[path, "--label", "Section", "--max-features", "1"],
        &[],
    );
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--max-features"));
    assert_eq!(env.count(&db, "MATCH (n:Section) RETURN count(n) AS c"), 0);
    let ok = env.run_json(
        "geo-import",
        &db,
        &[
            path,
            "--label",
            "Section",
            "--max-features",
            "2",
            "--max-transfer-bytes",
            &file.metadata().unwrap().len().to_string(),
        ],
    );
    assert_eq!(ok["nodesCreated"], 2);
}

#[test]
fn cancellation_and_progress_are_outside_the_manifest() {
    let Some(env) = Env::new() else { return };
    env.install("geo-import");
    let db = env.store("controls");
    let file = workspace_root().join("examples/roadside/public/sections.geojson");
    let opts = [file.to_str().unwrap(), "--label", "Section"];
    let event = env.path("events.jsonl");
    let stop = env.path("stop");
    std::fs::write(&stop, "").unwrap();
    let out = env.run_raw(
        "geo-import",
        &db,
        &opts,
        &[
            ("RELATE_GEO_CANCEL_FILE", stop.to_str().unwrap()),
            ("RELATE_GEO_PROGRESS_FILE", event.to_str().unwrap()),
        ],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("cancelled"));
    assert_eq!(env.totals(&db).nodes, 0);
    let events = |path: &std::path::Path| {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(events(&event).last().unwrap()["phase"], "cancelled");
    let stream = env.path("success.jsonl");
    let run = env.run_json_env(
        "geo-import",
        &db,
        &opts,
        &[("RELATE_GEO_PROGRESS_FILE", stream.to_str().unwrap())],
    );
    let all = events(&stream);
    assert_eq!(all[0]["phase"], "start");
    let last = all.last().unwrap();
    assert_eq!(last["phase"], "complete");
    assert_eq!(last["operationId"], run["run"]);
    assert_eq!(last["rowsSent"], json!(2));
    assert_eq!(last["rowsSent"], run["rowsSent"]);
    assert_eq!(last["phases"], run["phases"]);
    assert!(!std::fs::read_to_string(&stream)
        .unwrap()
        .contains("sections.geojson"));
    let before = std::fs::read(&stream).unwrap();
    assert!(!env
        .run_raw(
            "geo-import",
            &db,
            &opts,
            &[("RELATE_GEO_PROGRESS_FILE", stream.to_str().unwrap())]
        )
        .status
        .success());
    assert_eq!(before, std::fs::read(&stream).unwrap());
}
