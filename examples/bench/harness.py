#!/usr/bin/env python3
"""Run the spatial question benchmark.

Five arms answer the questions in `questions.json`; `scorer.py` grades each
answer against `ground_truth.json`:

| arm | what answers | needs |
| --- | --- | --- |
| `oracle` | the ground truth, written the way a model would write it | nothing |
| `null` | a constant per answer type (0, "unknown", an empty list, 00:00:00) | nothing |
| `alone` | the model, no tools | a model API key |
| `raw` | the model with `get_schema` and `read_cypher` over the raw view | a key, the raw store (`raw_store.py`) |
| `enriched` | the model with the same tools over the built store | a key, the built store |

`oracle` must score 100 % and `null` 0 %: together they show the scoring path
works. The three model arms are the measurement. They differ in one thing
each: `alone` has no tools; `raw` and `enriched` get the same prompt and the
same tools and differ only in the store behind them.

    python examples/bench/harness.py --arms oracle null
    # Paid trials require a matched snapshot and explicit ceilings. See protocol.md.
    python examples/bench/report.py                                          # write RESULTS.md

A run writes to `--out` (default `examples/bench/runs/latest`):
`results.jsonl` (one graded row per question, arm and repetition),
`errors.jsonl` (attempts that never produced an answer to grade: an API
error, a timeout, a reply from another model than the one asked for) and
`transcripts/` (every message and tool call). A run resumes: a row already in
`results.jsonl` is not asked again.

The model arms call the Anthropic API through the Python SDK and cost money.
The key is read by the SDK from `ANTHROPIC_API_KEY`; this file only checks
that the variable is set and never prints or stores it.
"""

from __future__ import annotations

import argparse
from pathlib import Path
import evidence
import datetime
import json
import os
import sys
import time

import questions as qs
import scorer
from tools import StoreTools, ToolRefusal

MODEL = "claude-opus-5-5"
EFFORT = "high"
MAX_TOKENS = 16000
MAX_ITERATIONS = 24
CASE_TIMEOUT_S = 600.0

FIXED_ARMS = ("oracle", "null")
MODEL_ARMS = ("alone", "raw", "enriched")
ARMS = FIXED_ARMS + MODEL_ARMS
ARM_TITLES = {
    "oracle": "oracle (the ground truth replayed)",
    "null": "null (a constant per answer type)",
    "alone": "model alone",
    "raw": "model + read_cypher, raw store",
    "enriched": "model + read_cypher, enriched store",
}

#: Row statuses beyond the scorer's four. None of them counts as correct.
#: `truncated`: the reply hit max_tokens. `refusal`: the model declined.
#: `step_limit`: the tool loop reached its turn limit without an answer.
EXTRA_STATUSES = ("truncated", "refusal", "step_limit")

_JSON_TYPES = {
    "integer": {"type": "integer"},
    "number": {"type": "number"},
    "string": {"type": "string"},
    "time": {"type": "string"},
    "set": {"type": "array", "items": {"type": "string"}},
    "list": {"type": "array", "items": {"type": "string"}},
}

_FORMATS = {
    "integer": "a whole number",
    "number": "a number, in the unit the question names, without the unit",
    "string": "a string: the name or value exactly as the data spells it, nothing else",
    "time": "a time of day as HH:MM:SS",
    "set": "an array of strings, in any order",
    "list": "an array of strings, in the order asked for",
}


# ── the fixed arms ──────────────────────────────────────────────────────────


def oracle_answer(question: dict, truth):
    """The ground truth in the form a model is asked for: a time as a clock
    string, everything else as it is."""
    if question["answer_type"] == "time":
        return qs.clock(truth)
    return truth


def null_answer(question: dict):
    return {"integer": 0, "number": 0, "string": "unknown", "time": "00:00:00", "set": [], "list": []}[
        question["answer_type"]
    ]


# ── the model arms ──────────────────────────────────────────────────────────


def system_prompt(data: dict, with_tools: bool) -> str:
    """What every question of an arm is asked under. `raw` and `enriched`
    get the same text."""
    lines = [
        "You answer questions about one dataset of downtown Portland, Oregon. "
        "Each question has one answer that was computed from that dataset.",
        "",
        "Definitions every question uses:",
        *[f"- {d}" for d in data["definitions"]],
        "",
    ]
    if with_tools:
        lines.append(
            "The dataset is in a graph store. You have two tools over it: get_schema, which describes "
            "what the store holds, and read_cypher, which runs one read-only Cypher statement. Compute "
            "the answer from the store with them; what you recall about Portland is not the dataset."
        )
    else:
        lines.append(
            "You have no access to the dataset. Answer from what you know, giving your best estimate."
        )
    lines += [
        "",
        "Reply with a JSON object: `answer` in the form the question asks for, and `method`, one "
        "sentence on how you got it. Set `answer` to null only if you can neither determine nor "
        "estimate it.",
    ]
    return "\n".join(lines)


def user_prompt(question: dict) -> str:
    return f"{question['question']}\n\nAnswer form: {_FORMATS[question['answer_type']]}."


def answer_schema(answer_type: str) -> dict:
    return {
        "type": "object",
        "properties": {
            "answer": {"anyOf": [_JSON_TYPES[answer_type], {"type": "null"}]},
            "method": {"type": "string"},
        },
        "required": ["answer", "method"],
        "additionalProperties": False,
    }


def make_tools(store: StoreTools, log: list):
    """The two store tools as tool-runner tools. Every call is appended to
    `log` with what it returned, for the transcript."""
    from anthropic import beta_tool
    from anthropic.lib.tools import ToolError

    def logged(name: str, arguments: dict, call):
        entry = {"tool": name, "input": arguments}
        log.append(entry)
        try:
            output = call()
        except ToolRefusal as refusal:
            entry.update(is_error=True, output=str(refusal))
            raise ToolError(str(refusal)) from None
        entry.update(is_error=False, output=output[:4000], output_chars=len(output))
        return output

    @beta_tool
    def get_schema() -> str:
        """Describe the graph store.

        Returns every node label with its property names, types and node count, and the
        relationship types that leave it with their properties. Call this before writing Cypher,
        and again whenever a statement fails on a name.
        """
        return logged("get_schema", {}, store.get_schema)

    @beta_tool
    def read_cypher(statement: str) -> str:
        """Run one read-only Cypher statement on the graph store.

        Returns its rows as JSON: {"columns": [...], "rows": [...]}. Use it for every fact you
        need from the dataset. Writes and schema changes are refused. At most 200 rows come back
        and long strings (geometry as WKT) are cut, so aggregate in Cypher (count, sum, min,
        collect) rather than fetching rows to count yourself. A statement that runs longer than
        20 seconds is stopped.

        Args:
            statement: One Cypher statement, with every value written inline (no $parameters).
        """
        return logged("read_cypher", {"statement": statement}, lambda: store.read_cypher(statement))

    return [get_schema, read_cypher]


class Attempt(Exception):
    """An attempt that produced nothing to grade. Goes to errors.jsonl."""

    def __init__(self, failure: str, detail: str):
        super().__init__(f"{failure}: {detail}")
        self.failure = failure
        self.detail = detail


def _usage(messages: list) -> dict:
    total = {"input_tokens": 0, "output_tokens": 0, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}
    for message in messages:
        for key in total:
            total[key] += getattr(message.usage, key, None) or 0
    return total


def ask_model(
    client,
    question: dict,
    system: str,
    store: StoreTools | None,
    model: str = MODEL,
    effort: str = EFFORT,
    max_iterations: int = MAX_ITERATIONS,
    case_timeout_s: float = CASE_TIMEOUT_S,
) -> dict:
    """Ask the model one question. Returns `{"answer", "status", "stop_reason",
    "model", "usage", "turns", "tool_calls", "transcript"}`; `status` is set
    only when the reply cannot be graded as an answer (`truncated`,
    `refusal`, `step_limit`, `unparseable`). Raises `Attempt` when there is
    no reply to grade at all."""
    import anthropic

    request = dict(
        model=model,
        max_tokens=MAX_TOKENS,
        thinking={"type": "adaptive"},
        output_config={"effort": effort, "format": {"type": "json_schema", "schema": answer_schema(question["answer_type"])}},
        system=system,
        messages=[{"role": "user", "content": user_prompt(question)}],
    )
    started = time.monotonic()
    replies: list = []
    tool_log: list = []
    try:
        if store is None:
            replies.append(client.with_options(timeout=case_timeout_s).messages.create(**request))
        else:
            runner = client.beta.messages.tool_runner(
                tools=make_tools(store, tool_log),
                max_iterations=max_iterations,
                cache_control={"type": "ephemeral"},
                timeout=case_timeout_s,
                **request,
            )
            for message in runner:
                replies.append(message)
                if time.monotonic() - started > case_timeout_s:
                    raise Attempt("timeout", f"the question took longer than {case_timeout_s:g} s")
    except anthropic.RateLimitError as error:
        raise Attempt("rate_limit", str(error)) from None
    except anthropic.APIStatusError as error:
        raise Attempt(f"api_status_{error.status_code}", str(error)) from None
    except anthropic.APIConnectionError as error:  # includes a request timeout
        raise Attempt("connection", str(error)) from None
    if not replies:
        raise Attempt("no_reply", "the tool runner yielded no message")
    for message in replies:
        if not str(message.model).startswith(model):
            raise Attempt("served_model_mismatch", f"asked for {model}, served by {message.model}")

    final = replies[-1]
    result = {
        "answer": None,
        "status": None,
        "stop_reason": final.stop_reason,
        "model": final.model,
        "usage": _usage(replies),
        "turns": len(replies),
        "tool_calls": len(tool_log),
        "tool_errors": sum(1 for call in tool_log if call.get("is_error")),
        "seconds": round(time.monotonic() - started, 2),
        "transcript": {
            "system": system,
            "user": user_prompt(question),
            "replies": [message.to_dict() for message in replies],
            "tool_calls": tool_log,
        },
    }
    if final.stop_reason == "max_tokens":
        result["status"] = "truncated"
    elif final.stop_reason == "refusal":
        result["status"] = "refusal"
    elif final.stop_reason == "tool_use":
        result["status"] = "step_limit"
    else:
        text = next((block.text for block in final.content if block.type == "text"), "")
        try:
            result["answer"] = json.loads(text)["answer"]
        except (ValueError, KeyError, TypeError):
            result["status"] = "unparseable"
    return result


# ── running and recording ───────────────────────────────────────────────────


def _append(path: str, row: dict) -> None:
    with open(path, "a", encoding="utf-8") as f:
        f.write(json.dumps(row, ensure_ascii=False) + "\n")


def read_rows(path: str) -> list[dict]:
    if not os.path.exists(path):
        return []
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def run(
    arms: list[str],
    out: str | None = None,
    ids: list[str] | None = None,
    limit: int | None = None,
    reps: int = 1,
    store: str = qs.STORE,
    raw_store: str = qs.RAW_STORE,
    model: str = MODEL,
    effort: str = EFFORT,
    client=None,
    log=print,
    rates=None,
) -> list[dict]:
    """Run the arms and return the graded rows (including rows a previous
    run of the same `out` already holds). With `out=None` nothing is written:
    that is how the notebook runs the fixed arms."""
    snapshot = evidence.verify()
    data = qs.load()
    truth = qs.load_ground_truth()["answers"]
    selected = [q for q in data["questions"] if not ids or q["id"] in ids]
    if limit:
        selected = selected[:limit]

    if client is None and any(a in MODEL_ARMS for a in arms) and rates is None:
        raise ValueError("Paid trials require an explicit budget")
    rows: list[dict] = []
    done: set[tuple] = set()
    if out:
        manifest = Path(out) / "run.json"
        if manifest.exists():
            previous = json.loads(manifest.read_text())
            if (previous.get("snapshot"), previous.get("model"), previous.get("effort"),
                    previous.get("rates")) != (snapshot, model, effort, rates):
                raise ValueError("Different snapshot, model, effort or rates. Use a new output directory.")
        elif (Path(out) / "results.jsonl").exists() or (Path(out) / "errors.jsonl").exists():
            raise ValueError("Cannot resume unversioned results")
        os.makedirs(os.path.join(out, "transcripts"), exist_ok=True)
        rows = read_rows(os.path.join(out, "results.jsonl"))
        done = {(r["arm"], r["id"], r["rep"]) for r in rows}
        with open(os.path.join(out, "run.json"), "w", encoding="utf-8") as f:
            json.dump(
                {
                    "updated": datetime.datetime.now().isoformat(timespec="seconds"),
                    "snapshot": snapshot,
                    "rates": rates,
                    "questions_version": data["version"],
                    "ground_truth_computed": qs.load_ground_truth()["computed"],
                    "model": model,
                    "effort": effort,
                    "stores": {"enriched": store, "raw": raw_store},
                },
                f,
                indent=2,
            )

    for arm in arms:
        if arm not in ARMS:
            raise ValueError(f"unknown arm {arm!r}; choose from {', '.join(ARMS)}")
        tools = None
        if arm in MODEL_ARMS:
            if client is None:
                import anthropic

                client = anthropic.Anthropic(max_retries=0)
            if arm != "alone":
                path = store if arm == "enriched" else raw_store
                if not os.path.isdir(path):
                    raise FileNotFoundError(f"the {arm} arm needs the store at {path}")
                tools = StoreTools(path)
        system = system_prompt(data, with_tools=tools is not None)
        try:
            for question in selected:
                for rep in range(reps):
                    if (arm, question["id"], rep) in done:
                        continue
                    row = {
                        "arm": arm,
                        "id": question["id"],
                        "rep": rep,
                        "category": question["category"],
                        "enrichment": bool(question["enrichment"]),
                    }
                    if arm == "oracle":
                        answer, status = oracle_answer(question, truth[question["id"]]), None
                    elif arm == "null":
                        answer, status = null_answer(question), None
                    else:
                        started = time.monotonic()
                        try:
                            reply = ask_model(client, question, system, tools, model=model, effort=effort)
                        except Attempt as failed:
                            log(f"{arm} {question['id']}: {failed.failure}")
                            if out:
                                _append(os.path.join(out, "errors.jsonl"), {**row, "failure": failed.failure, "seconds": time.monotonic() - started})
                            continue
                        transcript = reply.pop("transcript")
                        answer, status = reply.pop("answer"), reply.pop("status")
                        row.update(reply)
                        if rates:
                            usage = reply["usage"]
                            inputs = sum(v for k, v in usage.items() if k != "output_tokens")
                            row["usd_upper"] = (inputs*rates["input"] + usage["output_tokens"]*rates["output"]) / 1e6
                        if out:
                            folder = os.path.join(out, "transcripts", arm)
                            os.makedirs(folder, exist_ok=True)
                            with open(os.path.join(folder, f"{question['id']}.r{rep}.json"), "w", encoding="utf-8") as f:
                                json.dump(transcript, f, indent=1, ensure_ascii=False, default=str)
                    if status is None:
                        graded = scorer.grade(question, truth[question["id"]], answer)
                        status, detail = graded.status, graded.detail
                    else:
                        detail = ""
                    row.update(answer=answer, status=status, correct=status == "correct", detail=detail)
                    rows.append(row)
                    if out:
                        _append(os.path.join(out, "results.jsonl"), row)
        finally:
            if tools is not None:
                tools.close()
        scored = [r for r in rows if r["arm"] == arm]
        log(f"{arm}: {sum(r['correct'] for r in scored)} of {len(scored)} correct")
    return rows


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--arms", nargs="+", default=list(FIXED_ARMS), choices=ARMS, help="which arms to run")
    parser.add_argument("--out", default=os.path.join(qs.HERE, "runs", "latest"), help="the run directory")
    parser.add_argument("--ids", nargs="+", help="only these question ids")
    parser.add_argument("--limit", type=int, help="only the first N questions")
    parser.add_argument("--reps", type=int, default=1, help="repetitions of each question per model arm")
    parser.add_argument("--store", default=qs.STORE, help="the built (enriched) store")
    parser.add_argument("--raw-store", default=qs.RAW_STORE, help="the raw view (raw_store.py makes it)")
    parser.add_argument("--model", default=MODEL)
    parser.add_argument("--effort", default=EFFORT, choices=["low", "medium", "high", "xhigh", "max"])
    parser.add_argument("--allow-paid", action="store_true")
    parser.add_argument("--usd-limit", type=float)
    parser.add_argument("--context-tokens", type=int)
    parser.add_argument("--max-input-usd-mtok", type=float)
    parser.add_argument("--max-output-usd-mtok", type=float)
    args = parser.parse_args(argv)
    rates = None
    paid = [arm for arm in args.arms if arm in MODEL_ARMS]
    if paid:
        import ground_truth
        if not args.allow_paid or os.environ.get("CI"):
            parser.error("Hosted execution is disabled. See protocol.md for local opt-in.")
        evidence.verify()
        rates = dict(context=args.context_tokens, input=args.max_input_usd_mtok,
                     output=args.max_output_usd_mtok, budget=args.usd_limit,
                     turns=MAX_ITERATIONS, tokens=MAX_TOKENS)
        selected = [q for q in qs.load()["questions"] if not args.ids or q["id"] in args.ids]
        if args.limit is not None and args.limit < 1:
            parser.error("Choose a positive question limit")
        count = len(selected[:args.limit])
        if any(v is None for v in rates.values()):
            parser.error("Set model context length, both upper prices and the USD limit")
        ceiling = evidence.reserve(paid, count, args.reps, rates)
        if not os.path.isdir(args.store):
            parser.error("A verified full store is required")
        import relate
        conn = relate.connect(args.store, read_only=True)
        try:
            observed = ground_truth.fingerprint(conn)
            day = conn.execute("MATCH (r:GeoImportRun {tool:'gtfs-to-graph'}) RETURN r.args AS args").single()
        finally:
            conn.close()
        if (observed != qs.load_ground_truth()["store"] or not day
                or str(json.loads(day["args"]).get("date")) != "20261118" or ground_truth.check(args.store)):
            parser.error("Full store differs from the pinned edition. Refusing to grade.")
        if "raw" in paid:
            if not os.path.isdir(args.raw_store) or ground_truth.compare_raw(args.raw_store)["problems"]:
                parser.error("Raw view does not match the paired control answers")
        print(f"Preflight ceiling USD {ceiling:.4f} for this invocation at supplied upper rates")

    if any(arm in MODEL_ARMS for arm in args.arms) and not os.environ.get("ANTHROPIC_API_KEY"):
        print(
            "The model arms call the Anthropic API. Set ANTHROPIC_API_KEY in the environment "
            "(the SDK reads it; this script does not) and run again. The oracle and null arms need no key.",
            file=sys.stderr,
        )
        return 2
    reps = {arm: (args.reps if arm in MODEL_ARMS else 1) for arm in args.arms}
    for arm in args.arms:
        run([arm], out=args.out, ids=args.ids, limit=args.limit, reps=reps[arm], store=args.store,
            raw_store=args.raw_store, model=args.model, effort=args.effort, rates=rates)  # fmt: skip
    print(f"rows are in {os.path.join(args.out, 'results.jsonl')}; python examples/bench/report.py writes the table")
    return 0


if __name__ == "__main__":
    sys.exit(main())
