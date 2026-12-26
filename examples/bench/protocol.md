# Reproducing the Portland comparison

## Offline checks

From the repository root use the [example environment](../tools/README.md#requirements)
and follow [the isolated replay instructions](fixtures/README.md#reproduce-the-tests).
The archive is a projection. Its reduced graph can verify 66 Cypher
answers but cannot support a fair model comparison because it drops
geometry and columns that the raw arm could use.

```sh
out=$(mktemp -d)
python examples/bench/harness.py --arms oracle null --out "$out"
python examples/bench/report.py --run "$out" --out "$out/checks.md"
python -m pytest examples/bench/test_evidence.py
```

Expect 66 correct oracle responses, zero correct constant responses
and no scored model pairs. Notebook 19 shows the independent Python
reductions for eight questions spanning all six categories. The four
simulated pairs exercise scoring and missing cost data only.

## Identify the edition before any trial

[snapshot.json](snapshot.json) records the original manifest digest,
Overture release, sampled TriMet service day and SHA-256 of the projection,
questions, answers, prompt builders, scorer, report and tools. Match
the original pack's manifest against the recorded digest before restoring
the full store. Retain the manifest, verified parts, tool versions and
exact SDK version with the private run. The current public URL can move.
A current Portland rebuild may cover a different day.

Use the full 157,403-node, 304,059-relationship edition built for
2026-11-18, with calls from the first 1,000 trips by ID. Check the
full store's label and relationship counts, ordered importer versions,
service date and all 66 answers. Make a new raw view from this store
for every independent trial and confirm that only the 16 controls
retain their answers.

```sh
trial=$(mktemp -d)
python examples/bench/ground_truth.py --store "$FULL" --check
python examples/bench/raw_store.py --store "$FULL" --out "$trial/raw"
python examples/bench/ground_truth.py --raw "$trial/raw"
```

Counts and answers alone cannot identify every source byte. If the
original edition is unavailable, keep the comparison unrun. To evaluate
a new release, use a separate edition. Archive its source manifest and
projection, review the changed definitions, dates and answer differences,
repeat the independent checks and pin the new hashes from `evidence.hashes()`
in review. Keep previous trials separate. The harness refuses to resume
a run under different rates, effort, model or snapshot.

## Optional paid trial

Hosted trials send questions and tool results to the API. Use only data
approved for that purpose. Review the store for personal or private
fields. Keep `ANTHROPIC_API_KEY` in the local environment and the
run directory private. It contains transcripts, tool replies and answers.
The CLI refuses hosted arms in CI and requires explicit local consent.

Choose a pinned model supported by the installed Anthropic SDK. Record
the complete context limit in tokens and conservative USD prices per
million input and output tokens. Include cache premiums, long-context
pricing and any other applicable charges. Set a separate provider
spending cap. The preflight estimate depends on these user-supplied
bounds and applies to **one invocation**, including any resume.

For each selected question and repetition, reserve 24 requests per
tool arm and one for `alone` if selected. Each request reserves
`(context × input price + 16,000 × output price) / 1,000,000` USD.
For example, with hypothetical prices of $5 and $10 and a 200,000-token
context, one raw/enriched pair reserves 48 × $1.16 = $55.68.
The CLI rejects an insufficient ceiling and disables automatic retries.
Check the provider ledger before retrying after a timeout.

After setting the variables below, this command **can spend money**.
The same invocation applies common questions, tool limits, prompt,
model, effort and repetitions to both arms.

```sh
python examples/bench/harness.py --arms raw enriched --limit 1 --reps 1 \
  --model "$MODEL" --effort medium --store "$FULL" --raw-store "$trial/raw" \
  --out "$trial/results" --allow-paid --context-tokens "$CONTEXT" \
  --max-input-usd-mtok "$INPUT" --max-output-usd-mtok "$OUTPUT" --usd-limit "$BUDGET"
python examples/bench/report.py --run "$trial/results" --out "$trial/report.md"
```

## Interpret the tables

The first table summarizes graded replies over all repetitions.
The primary paired comparison uses repetition zero, once per question
attempted in both arms. A missing arm remains unpaired. A refusal,
abstention or failed request scores zero. A successful retry replaces
that failure for the pair. The error log retains the attempts. Known
charges and timings describe the selected outcomes only. Unknown costs
stay missing even if the provider charged for a failed request.

Inspect the 50 enrichment questions, 16 controls and each task separately.
Report coverage before quoting accuracy. Wilson 95% intervals summarize
each arm's paired sample. Questions share geography and a walk origin,
so these descriptive intervals cannot establish an independent effect,
statistical significance of a gap or performance in a new city.
