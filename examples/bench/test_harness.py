"""The harness end to end without a model: the question file, the fixed
arms, the report, and the model path driven through the real SDK tool runner
against a scripted transport (no network, no key)."""

import collections
import json
import os
import shutil

import pytest

import ground_truth
import harness
import questions as qs
import report
import scorer

HAVE_STORE = os.path.isdir(qs.STORE)
RAW = os.environ.get("BENCH_RAW_STORE") or qs.RAW_STORE


# ── the question file and the ground truth on file ──────────────────────────


def test_the_question_file_is_well_formed():
    data = qs.load()
    questions = data["questions"]
    assert 55 <= len(questions) <= 70
    assert len({q["id"] for q in questions}) == len(questions)
    for q in questions:
        assert set(q) >= {"id", "category", "question", "cypher", "answer_type", "tolerance"}
        assert q["question"].endswith(("?", "."))
        assert " AS answer" in q["cypher"], q["id"]
        assert set(q["tolerance"]) <= {"rel", "abs", "jaccard"}, q["id"]
    by_category = collections.Counter(q["category"] for q in questions)
    assert set(by_category) == {
        "walkshed-count", "walkshed-attribute", "network-distance", "containment", "earliest-arrival", "walk-and-ride",
    }  # fmt: skip
    assert min(by_category.values()) >= 8


def test_every_question_has_a_ground_truth_of_its_type():
    truth = qs.load_ground_truth()["answers"]
    questions = qs.load()["questions"]
    assert set(truth) == {q["id"] for q in questions}
    for q in questions:
        value = truth[q["id"]]
        if q["answer_type"] in ("integer", "time"):
            assert isinstance(value, int) and not isinstance(value, bool), q["id"]
        elif q["answer_type"] == "number":
            assert isinstance(value, (int, float)), q["id"]
        elif q["answer_type"] == "string":
            assert isinstance(value, str) and value, q["id"]
        else:
            assert isinstance(value, list) and value and all(isinstance(v, str) for v in value), q["id"]


def test_enrichment_is_read_off_the_cypher():
    assert qs.enrichment_used("MATCH (p:Place)-[:IN_WALKSHED]->(:Isochrone {band: 900}) RETURN count(p)") == [
        "IN_WALKSHED",
        "Isochrone",
    ]
    assert qs.enrichment_used("MATCH (:Stop)-[:WALK]->(:Junction)-[r:REACHABLE]->(i:Isochrone) RETURN r.cost") == [
        "REACHABLE",
        "Isochrone",
    ]
    assert qs.enrichment_used("MATCH (a:Division)-[:PART_OF*]->(b) RETURN b.name") == []
    assert qs.enrichment_used("MATCH (a:StopTime)-[:RIDE*]->(b)-[:AT]->(:Stop) RETURN min(b.arrivesS)") == []
    # A property or a longer name that merely contains one is not a use.
    assert qs.enrichment_used("MATCH (n:Thing) WHERE n.WITHIN = 1 RETURN n") == []
    assert qs.enrichment_used("MATCH (a)-[:WITHIN_SIGHT]->(b) RETURN a") == []


def test_the_set_holds_both_enrichment_questions_and_controls():
    questions = qs.load()["questions"]
    needs = [q for q in questions if q["enrichment"]]
    controls = [q for q in questions if not q["enrichment"]]
    assert len(needs) >= 40 and len(controls) >= 10
    assert {q["category"] for q in controls} == {"containment", "earliest-arrival"}


@pytest.mark.skipif(not HAVE_STORE, reason="the pdx store is not built")
def test_the_ground_truth_on_file_is_what_the_store_gives():
    assert ground_truth.check(qs.STORE) == []


@pytest.mark.skipif(not os.path.isdir(RAW), reason="no raw view (raw_store.py makes it; BENCH_RAW_STORE names it)")
def test_on_the_raw_view_only_the_controls_keep_their_answer():
    result = ground_truth.compare_raw(RAW)
    assert result["problems"] == []
    controls = {q["id"] for q in qs.load()["questions"] if not q["enrichment"]}
    assert {qid for qid, same in result["same"].items() if same} == controls


# ── the fixed arms ──────────────────────────────────────────────────────────


def test_the_oracle_scores_everything_and_the_null_arm_nothing():
    rows = harness.run(["oracle", "null"], out=None, log=lambda *_: None)
    oracle = [r for r in rows if r["arm"] == "oracle"]
    null = [r for r in rows if r["arm"] == "null"]
    assert len(oracle) == len(null) == len(qs.load()["questions"])
    assert all(r["correct"] for r in oracle)
    assert not any(r["correct"] for r in null)
    assert {r["status"] for r in null} == {"wrong"}  # graded and wrong, not skipped


def test_an_oracle_answer_one_step_outside_the_tolerance_fails():
    """The grader is not lenient: nudge every numeric truth just past its
    tolerance and none may pass."""
    truth = qs.load_ground_truth()["answers"]
    for q in qs.load()["questions"]:
        if q["answer_type"] not in ("integer", "number", "time"):
            continue
        value = truth[q["id"]]
        allowed = max(q["tolerance"].get("abs", 0), q["tolerance"].get("rel", 0) * abs(value))
        step = allowed + (1 if q["answer_type"] in ("integer", "time") else max(1e-6, abs(value) * 1e-6))
        for off in (value + step, value - step):
            assert not scorer.grade(q, value, off).correct, (q["id"], value, off)


def test_a_run_is_written_and_resumed(tmp_path):
    out = str(tmp_path / "run")
    harness.run(["oracle"], out=out, limit=5, log=lambda *_: None)
    rows = harness.run(["oracle", "null"], out=out, limit=5, log=lambda *_: None)
    assert len(rows) == 10
    assert len(harness.read_rows(os.path.join(out, "results.jsonl"))) == 10  # the first five were not asked again
    assert json.load(open(os.path.join(out, "run.json")))["model"] == harness.MODEL


# ── the report ──────────────────────────────────────────────────────────────


def test_the_report_says_plainly_that_the_model_arms_were_not_run():
    rows = harness.run(["oracle", "null"], out=None, log=lambda *_: None)
    text = report.render(rows)
    n = len(qs.load()["questions"])
    assert "**The model arms have not been run.**" in text
    assert f"| oracle (the ground truth replayed) | run | {n}/{n} | 100 % |" in text
    assert f"| null (a constant per answer type) | run | 0/{n} | 0 % |" in text
    for arm in harness.MODEL_ARMS:
        assert f"| {harness.ARM_TITLES[arm]} | not run | – | – |" in text
    assert "Not measured: those arms have not been run." in text
    assert "ANTHROPIC_API_KEY=..." in text


def test_the_report_recomputes_the_gap_from_the_rows():
    questions = qs.load()["questions"]
    rows = []
    for q in questions:
        base = {"id": q["id"], "rep": 0, "category": q["category"], "enrichment": bool(q["enrichment"])}
        rows.append({**base, "arm": "enriched", "status": "correct", "correct": True})
        right = not q["enrichment"]  # a made-up raw arm that gets only the controls
        rows.append({**base, "arm": "raw", "status": "correct" if right else "wrong", "correct": right})
    summary = report.summarise(rows)
    assert summary["enriched"]["enrichment_accuracy"] == 1.0
    assert summary["raw"]["enrichment_accuracy"] == 0.0
    assert summary["raw"]["control_accuracy"] == 1.0
    text = report.render(rows)
    assert "a gap of +100 points" in text
    assert "**Not every model arm has been run:** `alone`" in text
    assert "One repetition per question" in text


# ── the model path, with the real SDK loop and a scripted transport ─────────


def scripted_client(replies, seen):
    """An Anthropic client whose HTTP transport answers from `replies` in
    order and records each request body in `seen`. Nothing leaves the
    process."""
    anthropic = pytest.importorskip("anthropic")
    httpx2 = pytest.importorskip("httpx2")

    def handler(request):
        seen.append(json.loads(request.content))
        reply = {
            "id": f"msg_{len(seen)}",
            "type": "message",
            "role": "assistant",
            "model": harness.MODEL,
            "stop_sequence": None,
            "usage": {"input_tokens": 100, "output_tokens": 20},
            **replies[len(seen) - 1],
        }
        return httpx2.Response(200, json=reply)

    return anthropic.Anthropic(
        api_key="not-a-key",  # never sent anywhere: the transport is the function above
        max_retries=0,
        http_client=anthropic.DefaultHttpxClient(transport=httpx2.MockTransport(handler)),
    )


def tool_use(statement, n):
    return {
        "stop_reason": "tool_use",
        "content": [{"type": "tool_use", "id": f"toolu_{n}", "name": "read_cypher", "input": {"statement": statement}}],
    }


def final(answer, stop_reason="end_turn"):
    return {"stop_reason": stop_reason, "content": [{"type": "text", "text": json.dumps({"answer": answer, "method": "counted"})}]}


QUESTION = {"id": "t1", "category": "test", "question": "How many things are there?", "answer_type": "integer", "tolerance": {}}


@pytest.fixture(scope="module")
def things(tmp_path_factory):
    relate = pytest.importorskip("relate")
    if shutil.which("relate") is None:
        pytest.skip("the relate binary is not on PATH")
    path = str(tmp_path_factory.mktemp("bench") / "things")
    conn = relate.connect(path)
    conn.execute("UNWIND range(1, 3) AS i CREATE (:Thing {key: toString(i)})")
    conn.close()
    return path


def test_the_tool_loop_runs_the_tools_refuses_a_write_and_yields_a_gradable_answer(things):
    from tools import StoreTools

    seen = []
    client = scripted_client(
        [tool_use("CREATE (:Thing {key: 'x'})", 1), tool_use("MATCH (n:Thing) RETURN count(n) AS answer", 2), final(3)],
        seen,
    )
    with StoreTools(things) as store:
        reply = harness.ask_model(client, QUESTION, "system", store)
    assert reply["answer"] == 3 and reply["status"] is None
    assert scorer.grade(QUESTION, 3, reply["answer"]).correct
    assert reply["turns"] == 3 and reply["tool_calls"] == 2 and reply["tool_errors"] == 1
    assert reply["usage"]["input_tokens"] == 300 and reply["usage"]["output_tokens"] == 60

    calls = reply["transcript"]["tool_calls"]
    assert calls[0]["is_error"] and "Only MATCH queries are allowed" in calls[0]["output"]
    assert json.loads(calls[1]["output"]) == {"columns": ["answer"], "rows": [{"answer": 3}]}
    # The refusal went back to the model as an error result, and the store still holds three things.
    refused = seen[1]["messages"][-1]["content"][0]
    assert refused["type"] == "tool_result" and refused["is_error"] is True
    # The request is what the harness says it sends.
    first = seen[0]
    assert first["model"] == harness.MODEL and first["max_tokens"] == harness.MAX_TOKENS
    assert first["thinking"] == {"type": "adaptive"}
    assert first["output_config"]["effort"] == harness.EFFORT
    assert first["output_config"]["format"]["schema"]["properties"]["answer"] == {"anyOf": [{"type": "integer"}, {"type": "null"}]}
    assert [t["name"] for t in first["tools"]] == ["get_schema", "read_cypher"]
    assert "tool_choice" not in first and "temperature" not in first


def test_the_model_alone_gets_no_tools():
    seen = []
    reply = harness.ask_model(scripted_client([final(7)], seen), QUESTION, "system", None)
    assert reply["answer"] == 7 and reply["tool_calls"] == 0
    assert "tools" not in seen[0]


def test_a_null_answer_is_no_answer_not_wrong():
    reply = harness.ask_model(scripted_client([final(None)], []), QUESTION, "system", None)
    assert reply["answer"] is None and reply["status"] is None
    assert scorer.grade(QUESTION, 3, reply["answer"]).status == "no_answer"


@pytest.mark.parametrize("stop_reason, status", [("max_tokens", "truncated"), ("refusal", "refusal")])
def test_a_reply_that_ends_without_an_answer_is_not_graded_as_one(stop_reason, status):
    reply = harness.ask_model(scripted_client([final(3, stop_reason)], []), QUESTION, "system", None)
    assert reply["status"] == status and reply["answer"] is None


def test_text_that_is_not_the_json_asked_for_is_unparseable():
    replies = [{"stop_reason": "end_turn", "content": [{"type": "text", "text": "about three"}]}]
    assert harness.ask_model(scripted_client(replies, []), QUESTION, "system", None)["status"] == "unparseable"


def test_a_tool_loop_that_hits_its_turn_limit_is_a_step_limit(things):
    from tools import StoreTools

    replies = [tool_use("MATCH (n:Thing) RETURN count(n) AS answer", n) for n in range(1, 6)]
    with StoreTools(things) as store:
        reply = harness.ask_model(scripted_client(replies, []), QUESTION, "system", store, max_iterations=2)
    assert reply["status"] == "step_limit" and reply["answer"] is None


def test_a_reply_from_another_model_is_an_error_not_a_result():
    replies = [{**final(3), "model": "claude-some-other-model"}]
    with pytest.raises(harness.Attempt) as failed:
        harness.ask_model(scripted_client(replies, []), QUESTION, "system", None)
    assert failed.value.failure == "served_model_mismatch"


def test_an_api_error_is_an_attempt_not_a_wrong_answer(tmp_path):
    anthropic = pytest.importorskip("anthropic")
    httpx2 = pytest.importorskip("httpx2")
    body = {"type": "error", "error": {"type": "invalid_request_error", "message": "scripted failure"}}
    client = anthropic.Anthropic(
        api_key="not-a-key",
        max_retries=0,
        http_client=anthropic.DefaultHttpxClient(transport=httpx2.MockTransport(lambda request: httpx2.Response(400, json=body))),
    )
    out = str(tmp_path / "run")
    rows = harness.run(["alone"], out=out, limit=2, client=client, log=lambda *_: None)
    assert rows == []  # nothing graded
    errors = harness.read_rows(os.path.join(out, "errors.jsonl"))
    assert [e["failure"] for e in errors] == ["api_status_400", "api_status_400"]
    assert "errors (not graded)" in report.render(harness.run(["oracle"], out=None, log=lambda *_: None), errors)


def test_the_system_prompt_differs_between_arms_only_by_having_tools():
    data = qs.load()
    with_tools, without = harness.system_prompt(data, True), harness.system_prompt(data, False)
    assert with_tools != without
    for definition in data["definitions"]:
        assert definition in with_tools and definition in without
    # raw and enriched are built by the same call, so they cannot differ.
    assert harness.system_prompt(data, True) == with_tools
