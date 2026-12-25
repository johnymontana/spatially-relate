# Recipe: an agent asks the store over MCP

For direct geometry, routing, raster and import tools use the
[spatial MCP adapter](../../mcp/README.md). This recipe uses the Relate
server's schema and Cypher tools on an existing graph.

*The question: what does an agent get when a built store is served over the Model Context
Protocol, and how much of a spatial question is left for it to work out? It shows the claim
this toolchain makes about agents: once geometry has been turned into relationships, a
spatial question is a traversal, and writing a traversal is something a language model can
be asked to do. No language model was called to record this recipe. The client below is a
script; every request and response is what crossed the pipe.*

## 1. The store

`examples/tools/build_data.sh pdx` builds it (see [`examples/tools/README.md`](../../examples/tools/README.md)):
downtown Portland from Overture (places, buildings, streets, divisions), one TriMet service
day, Metro's tax lots, a ten- and a fifteen-minute walk-shed from Pioneer Courthouse Square,
and the joins of places, buildings and tax lots to those walk-sheds: 157,403 nodes and
304,059 relationships.

## 2. Serve it

```console
$ relate serve --mcp stdio -d examples/data/pdx --read-only
```

`--mcp stdio` speaks MCP on the process's stdin and stdout, which is how an MCP host starts
a local server; `--mcp 8000` serves the streamable HTTP transport on a port instead.
`--read-only` opens the store without a writer lease: it cannot be changed through this
server, and another process may still write it.

An MCP host is pointed at that command in its own configuration. The usual shape is below;
it was not run in a host for this recipe.

```json
{"mcpServers": {"pdx": {"command": "relate",
  "args": ["serve", "--mcp", "stdio", "-d", "/absolute/path/to/examples/data/pdx", "--read-only"]}}}
```

## 3. A client with no SDK

The stdio transport is one JSON-RPC message per line, so a client needs no SDK.
[`examples/bench/mcp_client.py`](../../examples/bench/mcp_client.py) starts the server,
sends `initialize` and `notifications/initialized`, and then calls tools. As a command it
runs a file of tool calls (one `{"name": …, "arguments": …}` object per line; here, the
calls of steps 4 to 6) and prints both directions:

```console
$ python examples/bench/mcp_client.py examples/data/pdx calls.jsonl --trim 0
$ relate serve --mcp stdio -d examples/data/pdx --read-only
--> {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "spatially-relate-recipe", "version": "0"}}}
<-- {"jsonrpc": "2.0", "id": 1, "result": {"capabilities": {"tools": {}}, "protocolVersion": "2025-06-18", "serverInfo": {"name": "relate-mcp", "version": "1.2.0"}}}
--> {"jsonrpc": "2.0", "method": "notifications/initialized"}
--> {"jsonrpc": "2.0", "id": 2, "method": "tools/list"}
<-- {"jsonrpc": "2.0", "id": 2, "result": {"tools": [
      {"name": "read_cypher", "description": "Execute one read-only Cypher statement. Returns the result's rows. Write and schema (DDL) statements are rejected.",
       "inputSchema": {"properties": {"statement": {"description": "The Cypher statement.", "type": "string"},
                                      "parameters": {"default": {}, "description": "The statement's parameters; a `rows` array feeds `$rows`.", "type": "object"}},
                       "required": ["statement"], "type": "object"},
       "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false, "title": "Read Cypher"}},
      {"name": "get_schema", "description": "Get the schema of the graph store: node labels with their property keys and inferred types, and the relationship types between them. `sample_size` bounds how many nodes and relationships are examined per label (larger is slower but more accurate; -1 examines all).",
       "inputSchema": {"properties": {"sample_size": {"description": "The sample size used to infer the graph schema. …", "type": "integer"}}, "type": "object"},
       "annotations": {"readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false, "title": "Get Schema"}}]}}
```

(The `tools/list` reply is one line on the wire; it is wrapped and its fields reordered
here, and one description is cut at the `…`.)

Two things to read off that. The server sends no `instructions`: a client learns the tool
names and nothing about the data. And a read-only server lists two tools. Served without
`--read-only`, the same store lists a third, `write_cypher` (step 9).

## 4. What is in the store: `get_schema`

```console
--> {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "get_schema", "arguments": {"sample_size": -1}}}
```

The reply is one text block of 8,705 characters: a JSON object keyed by label
(`Building`, `Connector`, `Division`, `GeoImportRun`, `Isochrone`, `Junction`, `Parcel`,
`Place`, `Route`, `Stop`, `StopTime`, `Trip`). Three of its entries whole, and part of a
fourth:

```json
"Isochrone": {"count": 2, "type": "node",
  "properties": {"areaM2": {"type": "Float"}, "band": {"type": "Float"}, "bbox": {"type": "List"}, "cost": {"type": "Float"},
                 "costS": {"type": "Float"}, "geom": {"type": "String"}, "geomType": {"type": "String"}, "junctionKey": {"type": "String"},
                 "key": {"type": "String"}, "loc": {"type": "Point"}, "nodes": {"type": "Integer"}, "originKey": {"type": "String"},
                 "originSnapM": {"type": "Float"}, "perimeterM": {"type": "Float"}, "profile": {"type": "String"}, "srid": {"type": "Integer"},
                 "unit": {"type": "String"}, "weight": {"type": "String"}},
  "relationships": {"ISOCHRONE_OF": {"direction": "out", "labels": ["Connector", "Junction"]}}}
"StopTime": {"count": 58900, "type": "node",
  "properties": {"arrivesS": {"type": "Integer"}, "departsS": {"type": "Integer"}, "key": {"type": "String"}, "routeKey": {"type": "String"},
                 "seq": {"type": "Integer"}, "stopKey": {"type": "String"}, "tripKey": {"type": "String"}},
  "relationships": {"AT": {"direction": "out", "labels": ["Stop"]},
                    "RIDE": {"direction": "out", "labels": ["StopTime"], "properties": {"seconds": {"type": "Integer"}}},
                    "WAIT": {"direction": "out", "labels": ["StopTime"], "properties": {"seconds": {"type": "Integer"}}}}}
"Parcel": {…, "relationships": {"IN_WALKSHED": {"direction": "out", "labels": ["Isochrone"]}, "WITHIN": {"direction": "out", "labels": ["Division"]}}}
"Junction": {…, "relationships": {"SEGMENT": {…},
  "REACHABLE": {"direction": "out", "labels": ["Isochrone"],
                "properties": {"cost": {"type": "Float"}, "costS": {"type": "Float"}, "profile": {"type": "String"}, "unit": {"type": "String"}, "weight": {"type": "String"}}}}}
```

**Ask for the whole store.** `sample_size` matters here. With no argument (and with 1,000)
the reply listed eleven relationship types and left out `REACHABLE`, which 5,714 of the
21,652 junctions carry; with 100 it listed ten. Only 10,000 and -1 (everything, 1.5 s on
this store) listed all twelve. The default also missed that a `Stop` can be `PART_OF` a
station, and five building properties that few buildings set. An agent that trusts the
default does not learn that the relationship behind the second question below exists.

That is enough to write every statement below: which labels exist, which relationship
leaves which label and where it lands, and what a relationship carries. It does not say
what `band` 900 means (seconds, here: `unit` is a property, its value is not in the
schema), nor that `WITHIN` was computed on whole geometries. Those come from the convention
and the skill (step 8).

## 5. Four questions, each one traversal

Each is one `tools/call` of `read_cypher`. The request is shown whole. The reply is a JSON
envelope in one text block (`rows`, and around them `columns`, `columnTypes`, the plan,
timings, notifications and zeroed write counters); the first is shown with its plan cut,
the rest as their `rows`.

**What is in the fifteen-minute walk-shed?** Coffee shops Overture is at least 90 % sure
of:

```console
--> {"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "read_cypher", "arguments": {"statement": "MATCH (p:Place)-[:IN_WALKSHED]->(i:Isochrone {band: 900}) WHERE p.category = 'coffee_shop' AND p.confidence >= 0.9 RETURN count(p) AS coffeeShops, collect(p.name)[0..5] AS five"}}}
<-- {"jsonrpc": "2.0", "id": 4, "result": {"content": [{"text": "{\"columnTypes\":[\"INTEGER\",\"LIST\"],\"columns\":[\"coffeeShops\",\"five\"],\"elapsed_ms\":8.345042000000001,\"error\":null, … \"notifications\":[{\"category\":\"PERFORMANCE\",\"code\":\"Relate.Notification.Statement.MissingIndex\", …}], … \"plan\":{…}, … \"rows\":[{\"coffeeShops\":77,\"five\":[\"Floyd's Coffee Shop Old Town\",\"Cafe UNITED\",\"Aces Barista\",\"Deadstock Coffee Roasters\",\"Venster Coffee\"]}],\"stats\":{\"constraints_added\":0, …}}", "type": "text"}], "isError": false}}
```

The answer is 77. The whole envelope was 2,640 characters in this recording (the timings
vary its length by a few), of which the rows are 134: a client that hands the text to a
model unchanged spends most of it on the plan.

**Which transit stops are nearest by walking time?** The build wrote the walking time from
the square to every junction it reaches (`REACHABLE.cost`, seconds), and the transit
import attached each stop to a junction (`WALK`). Nearest by network is two hops:

```console
--> {"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "read_cypher", "arguments": {"statement": "MATCH (s:Stop)-[:WALK]->(:Junction)-[r:REACHABLE]->(:Isochrone) RETURN s.name AS stop, s.key AS id, round(r.cost) AS walkSeconds ORDER BY r.cost LIMIT 5"}}}
```

| stop | id | walkSeconds |
| --- | --- | --- |
| Pioneer Square South MAX Station | 8334 | 44 |
| Pioneer Square North MAX Station | 8383 | 46 |
| SW Yamhill & 6th | 13538 | 50 |
| Pioneer Courthouse/SW 6th Ave MAX Stn | 7777 | 53 |
| SW 6th & Yamhill | 7807 | 62 |

**What contains this tax lot?** A containment chain, with the address as a parameter:

```console
--> {"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "read_cypher", "arguments": {"statement": "MATCH path = (p:Parcel {SITEADDR: $address})-[:WITHIN]->(:Division)-[:PART_OF*]->(top:Division) WHERE NOT (top)-[:PART_OF]->() RETURN [n IN nodes(path)[1..] | n.name + ' (' + n.subtype + ')'] AS chain", "parameters": {"address": "1120 SW 5TH AVE"}}}}
```

```json
[{"chain": ["Multnomah County (county)", "Oregon (region)", "United States (country)"]}]
```

The first hop is a `geo-enrich` result (tax lots within the county polygon); the rest is
Overture's own hierarchy. The store joins tax lots to the county only, so the chain has no
neighbourhood in it.

**Leaving the square on foot at 08:00, when can I be at SE Powell & 12th?** Walk to a stop
in the walk-shed, board a vehicle that leaves after I get there, stay on it. Network cost
and timetable in one statement:

```console
--> {"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "read_cypher", "arguments": {"statement": "MATCH (s:Stop)-[:WALK]->(:Junction)-[r:REACHABLE]->(:Isochrone) MATCH (s)<-[:AT]-(a:StopTime)-[:RIDE*]->(b:StopTime)-[:AT]->(:Stop {key: $to}) WHERE a.departsS >= $leave + r.cost RETURN s.name AS board, round(r.cost) AS walkSeconds, a.routeKey AS route, a.departsS AS departsS, b.arrivesS AS arrivesS ORDER BY b.arrivesS, r.cost LIMIT 3", "parameters": {"to": "13792", "leave": 28800}}}}
```

| board | walkSeconds | route | departsS | arrivesS |
| --- | --- | --- | --- | --- |
| SW 5th & Taylor | 166 | 9 | 29400 | 30420 |
| SW 5th & Harvey Milk | 290 | 9 | 29279 | 30420 |
| SW 5th & Columbia | 439 | 9 | 29499 | 30420 |

Arrive 08:27:00 (30,420 seconds after midnight) on route 9, boarding at any of three
stops; the nearest is under three minutes away and its bus leaves at 08:10:00.
`geo-route --mode transit --from-stop 7640 --to-stop 13792 --depart 08:00` gives the same
arrival for the first of them (run with `--no-write --out`: "depart 08:00:00, arrive
08:27:00 (1620 s), 0 transfers, 1 legs").

This is a one-seat ride. A journey with a change is a search, not a pattern: use
`geo-route --mode transit` for it. Do not write it as a traversal over `WAIT`: in this
build, whose timetable is windowed to 1,000 trips, 11,787 `StopTime` nodes have no outgoing
`WAIT` though only 1,011 stops have calls, so a path along `WAIT` misses connections.

## 6. What `read_cypher` refuses

```console
--> {"jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": {"name": "read_cypher", "arguments": {"statement": "MATCH (i:Isochrone {band: 900}) SET i.note = 'seen' RETURN i.key"}}}
<-- {"jsonrpc": "2.0", "id": 8, "result": {"content": [{"text": "Only MATCH queries are allowed for read-query", "type": "text"}], "isError": true}}
--> {"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "write_cypher", "arguments": {"statement": "CREATE (:Note {text: 'hello'})"}}}
<-- {"jsonrpc": "2.0", "id": 9, "result": {"content": [{"text": "unknown tool 'write_cypher'", "type": "text"}], "isError": true}}
```

A refusal is a tool result with `isError`, not a protocol error, so a model sees it and can
correct itself. The message is narrower than the behaviour: `RETURN`, `UNWIND`, `CALL
db.labels()` and `SHOW INDEXES` are all accepted. `CREATE`, `MERGE`, `SET`, `REMOVE`,
`DELETE`, a writing `CALL { … }`, `FOREACH`, index DDL and `LOAD CSV` are all refused
(`examples/bench/test_tools.py` runs each and checks the store is unchanged afterwards).
There is no row cap on this surface: `MATCH (p:Place) RETURN p.name LIMIT 2000` returned
2,000 rows. A client should bound what it passes on.

## 7. A place the build did not start from

Everything so far followed relationships the build had made. Ask about somewhere else,
say a five-minute walk from Powell's City of Books, and there is nothing to follow.
With `read_cypher` alone there are two things to try, and both were run:

| Statement | Result |
| --- | --- |
| Straight line: `point.distance(p.loc, point({longitude: -122.6813, latitude: 45.5231})) <= 417` (five minutes at 5 km/h) | 2,247 places |
| Walk the arcs: `(a:Junction)-[:SEGMENT*1..N]->(b)` over pedestrian arcs, summing `lengthM` to at most 417 m. Tried from the square's own junction, where the answer is already stored | N = 6 reaches 66 junctions, N = 10 reaches 167; N = 14 had not returned after 30 s |

The first answers a different question (a disc, not a walk). The second cannot reach far
enough before the paths multiply: the store holds 825 junctions within 300 seconds' walk of
the square (417 m at 5 km/h, less where there are steps), and a ten-hop bound finds 167 of
them.

The packages make the relationship instead. MCP does not run them; the agent needs a shell
and somewhere it may write. On a copy:

```console
$ relate clone examples/data/pdx ./pdx-agent
$ relate run geo-route --mode isochrone --origin -122.6813,45.5231 --weight time --bands 300 --json -d ./pdx-agent
complete | merged 1 isochrone bands (1 created) for 1 origins (walk by time; bands 300 s)
$ relate run geo-enrich --from Place --to Isochrone --predicate within --type IN_WALKSHED \
    --to-where "n.band = 300" --dry-run --json -d ./pdx-agent
dry-run | dry run: 1166 :IN_WALKSHED relationships would be written (:Place → :Isochrone) | {'fromNodes': 19690, 'pairs': 1166, 'predicate': 'within', 'type': 'IN_WALKSHED'}
$ relate run geo-enrich --from Place --to Isochrone --predicate within --type IN_WALKSHED \
    --to-where "n.band = 300" --json -d ./pdx-agent
complete | merged 1166 :IN_WALKSHED relationships (1166 created) from 19690 :Place nodes (:Place → :Isochrone)
```

(Each line of output is the `status`, `message` and, for the dry run, `details` of the
JSON record `--json` prints.) Then it is a traversal again, over MCP:

```console
--> {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "read_cypher", "arguments": {"statement": "MATCH (p:Place)-[:IN_WALKSHED]->(i:Isochrone {band: 300}) WHERE p.category IS NOT NULL RETURN p.category AS category, count(*) AS n ORDER BY n DESC, category LIMIT 5"}}}
```

| category | n |
| --- | --- |
| historic_site | 30 |
| interior_design | 25 |
| software_development | 24 |
| coffee_shop | 23 |
| restaurant | 22 |

1,166 places are in that walk-shed; the 417 m disc held 2,247.

## 8. What the skill adds over raw Cypher, and what it does not

[`skills/spatially-relate/`](../../skills/spatially-relate/SKILL.md) is this repository's
agent skill: a page of instructions and a flag reference that an agent host loads beside
its tools. The MCP server gives an agent three tools and the schema. Measured against the
steps above, the skill adds:

- **How to make a relationship that is not there.** Step 7 is the skill's "which package
  answers which question" table and its worked walk-shed example: `geo-route --mode
  isochrone`, then `geo-enrich --predicate within`, then Cypher. Nothing on the MCP
  surface says the packages exist.
- **Not to route in Cypher.** "Use `geo-route` for routing rather than variable-length
  Cypher over `SEGMENT` on a real city (too many paths)" is the second row of step 7's
  table, said in advance.
- **What a relationship means.** `(a)-[:WITHIN]->(b)` means a is within b, and `within`
  means the whole geometry (a building that straddles the walk-shed's edge is not in it);
  symmetric relationships are stored once and matched without an arrow; `SEGMENT` is one
  relationship per direction of travel. The schema gives the names and directions only.
- **What a result's properties mean.** `band` is a float in metres unless `--weight time`
  made it seconds; the origin was snapped and `originSnapM` says how far; the polygon is a
  hull of the junctions reached; a `Junction` is any network node, not only an
  intersection.
- **How to read a run.** Pass `--json`, check `status`, read `details.pairs` from a dry run
  before writing (the 1,166 above), and do not retry because a re-run created nothing.
- **Data caveats that change answers.** `category` and `basic_category` give different
  counts (step 5's 77 uses `category`); nothing is filtered on `confidence` at import; the
  imported box must be larger than the question, or a walk-shed is cut off at its edge.

What it does not do:

- It is not delivered by the server. `initialize` returns no instructions, so a client
  that connects over MCP and nothing else has none of the above; the host has to load the
  skill.
- It does not describe this store. `IN_WALKSHED` is a name this build chose (`--type`),
  the bands are 600 and 900 seconds, tax lots are joined to the county and to nothing
  smaller. That comes from `get_schema` and the stored `GeoImportRun` records, per store.
- It does not cover the transit shapes used in step 5 (`StopTime`, `AT`, `RIDE`, `WALK`):
  it names `gtfs-to-graph` and `geo-route --mode transit` and stops there. The shapes are
  in [`docs/conventions.md`](../conventions.md).
- It does not mention MCP, and it does not make the model's Cypher correct. Whether a
  model, given the skill, picks the right relationship more often is what
  [`examples/bench/`](../../examples/bench/RESULTS.md) is built to measure; its model arms
  have not been run.

## 9. Places as memory anchors

An agent's notes can hang off the same nodes. A note is an `(:Observation {text, at,
embedding})` with an `AT` relationship to a `Place`; recalling one can then weigh what it
says, how old it is and how far away the place is, in one statement. This needs a writable
store, so it runs on the copy from step 7, served without `--read-only`:

```console
$ relate run geo-route --mode snap --snap-label Place --json -d ./pdx-agent
complete | merged 19690 NEAREST_NODE relationships (19690 created) from 19690 :Place features to :Junction (walk network, within 250 m)
```

That gives every place a position on the street network, so its walking time from the
square is `(p)-[:NEAREST_NODE]->(:Junction)-[r:REACHABLE]->(:Isochrone)`. The rest goes
through MCP. The script was run as written; `embed` is a stand-in (a hashed bag of words),
because no embedding model was available where this was recorded. Similarity from it means
shared words, nothing more.

```python
import json, math, re, sys, zlib
sys.path.insert(0, "examples/bench")
from mcp_client import McpStdio

def embed(text, dims=64):
    """A stand-in for an embedding model: a hashed bag of words, unit length."""
    vector = [0.0] * dims
    for word in re.findall(r"[a-z]+", text.lower()):
        if len(word) > 3:                      # drops most function words
            h = zlib.crc32(word.encode())
            vector[h % dims] += 1.0 if (h >> 16) & 1 else -1.0
    norm = math.sqrt(sum(v * v for v in vector)) or 1.0
    return [round(v / norm, 4) for v in vector]

NOW, DAY = 1795478400000, 86_400_000           # 2026-11-23T00:00:00Z, in milliseconds
notes = [                                      # (key, the Place's key, text, days ago)
    ("obs-1", "e01761e1-b38d-4573-8306-29511710756e", "Quiet in the morning, good coffee, easy to work for an hour", 2),
    ("obs-2", "c44719af-23d2-49f8-8d2e-429bfba9e49d", "Good coffee but loud and no seats at lunch", 40),
    ("obs-3", "b7664793-11a1-442b-97e3-11bd3a4b1dfc", "Quiet tables and coffee, fine place to work, closes at three", 90),
    ("obs-4", "5bc80295-e14f-4362-9c25-f2548b93d92e", "The user bought two maps of Oregon here", 10),
    ("obs-5", "e5812d2b-30e2-4651-b304-239b54382846", "Long wait for a table on Friday evening", 5),
    ("obs-6", "6ebc93a7-b2c0-4fcb-bbce-9cc43ca4126d", "Stationery and Japanese books, the user wants to come back", 20),
]
rows = [{"key": k, "place": p, "text": t, "at": NOW - days * DAY, "embedding": embed(t)} for k, p, t, days in notes]

INDEX = """CREATE VECTOR INDEX observation_embedding IF NOT EXISTS FOR (o:Observation) ON (o.embedding)
OPTIONS {indexConfig: {`vector.dimensions`: 64, `vector.similarity_function`: 'cosine'}}"""
REMEMBER = """UNWIND $rows AS row
MATCH (p:Place {key: row.place})
MERGE (o:Observation {key: row.key})
SET o.text = row.text, o.at = row.at, o.embedding = row.embedding
MERGE (o)-[:AT]->(p)"""
RECALL = """MATCH (o:Observation)
  SEARCH o IN (VECTOR INDEX observation_embedding FOR $q LIMIT 6) SCORE AS similarity
MATCH (o)-[:AT]->(p:Place)-[:NEAREST_NODE]->(:Junction)-[r:REACHABLE]->(:Isochrone)
WITH o, p, similarity, r.cost AS walkS, ($now - o.at) / 86400000.0 AS ageDays
WHERE similarity > 0.55
RETURN o.text AS note, p.name AS place, round(similarity, 3) AS similarity,
       round(ageDays) AS ageDays, round(walkS) AS walkS,
       round(similarity * exp(-ageDays / 60.0) * exp(-walkS / 600.0), 3) AS rank
ORDER BY rank DESC"""

with McpStdio(sys.argv[1], read_only=False) as mcp:      # a scratch copy: this session writes
    print([tool["name"] for tool in mcp.request("tools/list")["tools"]])
    for statement, parameters in [(INDEX, {}), (REMEMBER, {"rows": rows})]:
        text, is_error = mcp.call("write_cypher", statement=statement, parameters=parameters)
        print(is_error, {k: v for k, v in json.loads(text)["stats"].items() if v})
    q = embed("a quiet place to work with coffee")
    text, _ = mcp.call("read_cypher", statement=RECALL, parameters={"q": q, "now": NOW})
    for row in json.loads(text)["rows"]:
        print(row)
```

```console
$ python anchors.py ./pdx-agent
['write_cypher', 'read_cypher', 'get_schema']
False {'indexes_added': 1}
False {'labels_added': 6, 'nodes_created': 6, 'properties_set': 24, 'relationships_created': 6}
```

The six notes are made up; the places and their keys are the store's. `write_cypher`
returns the engine's mutation counters, and a second run of the same script creates
nothing (`MERGE` on `key`; its counters were `{}` and `{'properties_set': 18}`). The recall, for "a quiet place to work with coffee":

| note | place | similarity | ageDays | walkS | rank |
| --- | --- | --- | --- | --- | --- |
| Quiet in the morning, good coffee, easy to work for an hour | Courier Coffee | 0.838 | 2 | 406 | 0.412 |
| Long wait for a table on Friday evening | Deschutes Brewery Portland Public House | 0.6 | 5 | 607 | 0.201 |
| Good coffee but loud and no seats at lunch | 40 LBS Coffee Bar | 0.6 | 40 | 299 | 0.187 |
| Quiet tables and coffee, fine place to work, closes at three | Caffe Umbria | 0.816 | 90 | 304 | 0.11 |

By similarity alone the first and last notes are nearly level (0.838 and 0.816). Recency
and walking time separate them: one is two days old, the other ninety.

What is and is not shown: the vector index, the `SEARCH` clause followed by a traversal in
the same statement, and the arithmetic all run on relate 1.2.0 (so does
`CALL db.index.vector.queryNodes('observation_embedding', k, $q)`). A vector index in
relate is an exact scan, with no approximate structure behind it. `vector.similarity.cosine`
is rebounded to 0..1, so 0.5 means unrelated, hence the floor at 0.55. The decay constants
(60 days, 600 seconds) are arbitrary. The second row is the stand-in embedding at work:
that note shares no meaning with the question. Walking time is from the one origin the
build used; "from where the agent is now" needs an isochrone from there (step 7) or
`geo-route --mode matrix`. No memory framework is involved.

## Notes

- Recorded on 2026-11-23 with relate 1.2.0 against the `pdx` store as built by
  `examples/tools/build_data.sh` (its run records say the 0.2.0 packages built it; Overture
  release `2026-11-18.0`, TriMet service day `20261118`). The package runs in steps 7 and 9
  used the 0.3.0 packages. Steps 3 to 6 ran against `examples/data/pdx` served read-only;
  steps 7 and 9 against a `relate clone` of it. The original store had the same 157,403
  nodes and 304,059 relationships afterwards.
- Statements over MCP take values as `parameters`, as in the third and fourth questions.
  A label or a relationship type cannot be a parameter.
- `get_schema` samples by default and can miss a relationship type that only some nodes of
  a label carry (step 4). Pass `{"sample_size": -1}` unless the store is too large to scan.
- The server stops when its stdin closes. It printed its notices (read-only mode, the
  transport, shutdown) on stderr, which a host should not parse.
- Not done here: a run inside an MCP host with a language model choosing the statements,
  the HTTP transport (`--mcp PORT`), and `--safe`, which by its help text refuses
  "agent-typical dangerous statement shapes" on the served store.
