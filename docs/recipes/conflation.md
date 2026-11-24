# Recipe: which of these are the same place?

*The question: two sources list the points of interest of the same streets and share no id.
Which records are the same place? It shows the shape of a conflation in a graph: candidate
generation is one spatial join the package does once; matching is then a query over a small
candidate set; and the pairs a person still has to decide are a relationship type of their
own, reviewed by traversal.*

Recorded on 2026-11-23 with relate 1.2.0 and the 0.3.0 packages, on Nob Hill and the Pearl
District in Portland, Oregon (2.3 km by 1.6 km). `examples/tools/build_data.sh conflation`
runs all of it and dumps the pack the app's *Same place, two names* story reads.

| Source | Pinned to | Licence |
| --- | --- | --- |
| OpenStreetMap | Geofabrik's Oregon extract, snapshot of 2026-01-01 (`oregon-260101.osm.pbf`, 244 MB) | ODbL 1.0, © OpenStreetMap contributors |
| Overture places | release `2026-11-18.0`, read from the public bucket | CDLA-Permissive-2.0 |

The Overture places of this area come from Meta, BrightQuery, Microsoft, Foursquare and
five smaller providers, not from OpenStreetMap, so this is two independent surveys. The
snapshot is ten months older than the release: a place that opened in between is in one
source only. Anything published from the store carries ODbL's terms for the OpenStreetMap
part.

## 1. Import both sides

```console
$ curl -fSLO https://download.geofabrik.de/north-america/us/oregon-260101.osm.pbf
$ BB="-122.705,45.522,-122.675,45.536"
$ relate run osm-to-graph oregon-260101.osm.pbf --network drive --bbox $BB \
    --tags amenity --tags shop --tags tourism --tags office --tags leisure \
    --tags craft --tags healthcare -d ./conflation
merged 1538 junctions (1538 created) and 4075 segments (4075 created) from 1203 of 1203 ways, 2115 places (2115 created), in oregon-260101.osm.pbf; run: f37083f561b9
```

8 s for the pass over the state's file. `osm-to-graph` writes a tagged *node* as a
`(:Place)`; it cannot import points without a street network, so the box's drivable streets
come too (`--network drive` is the smallest) and are not used here.

`overture-to-graph` writes `(:Place)` as well, and neither importer can be told another
label. One statement between the two imports keeps them apart (wrapped, with the two
indexes the importers give a label, in `examples/tools/make_conflation.py relabel`):

```console
$ python examples/tools/make_conflation.py relabel ./conflation
relabelled 2115 :Place nodes as :OsmPoi (818 with a name)

$ relate run overture-to-graph --theme places --release 2026-11-18.0 --bbox $BB -d ./conflation
merged 5117 places into :Place (5117 created) from s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/; run: e103785e985e
```

```cypher
MATCH (p:Place) SET p:OsmPoi REMOVE p:Place     // the relabel, run before the second import
```

2,115 OpenStreetMap points, of which 818 have a name (the rest are bike racks, benches,
post boxes), and 5,117 Overture places.

## 2. Candidates: one spatial join

```console
$ relate run geo-enrich --from OsmPoi --to Place --predicate dwithin --distance-m 50 \
    --type CANDIDATE --props distanceM --from-where "n.name IS NOT NULL" -d ./conflation
merged 22696 :CANDIDATE relationships (22696 created) from 818 :OsmPoi nodes (:OsmPoi → :Place, within 50 m); run: 0d2f8d34bafa
```

0.9 s. 22,696 pairs out of 818 × 5,117 = 4,185,706 possible: 27.8 for a point on average,
118 at most, and 3 named points have no Overture place within 50 m at all.

**Why 50 m.** `--dry-run` counts the candidates at other radii without writing them, and
once the names are normalised (step 3) a query counts the pairs with the same name out to
250 m:

| radius | candidates (`geo-enrich --dry-run`) | same-name pairs within it |
| --- | --- | --- |
| 25 m | 8,003 | 331 (88.0 %) |
| 50 m | 22,696 | 359 (95.5 %) |
| 75 m | 42,888 | 365 (97.1 %) |
| 100 m | 69,825 | 367 (97.6 %) |
| 250 m | 325,207 | 376 |

```cypher
MATCH (o:OsmPoi) WHERE o.nameNorm IS NOT NULL
MATCH (p:Place) WHERE p.nameNorm = o.nameNorm
WITH point.distance(o.loc, p.loc) AS d WHERE d <= 250
RETURN count(*) AS sameName, sum(CASE WHEN d <= 50 THEN 1 ELSE 0 END) AS within50
```

Going from 50 m to 100 m finds 8 more same-name pairs and triples the candidates. The
radius does cost matches: of the 17 same-name pairs between 50 and 250 m, 5 have the same
house number on both sides (one source puts Talise Garden 135 m from where the other
does), and 2 are another branch of a chain whose point is matched nearer by (Starbucks,
Bank of America).

## 3. Score the names

No package compares strings, so a helper does it through `relate-db`:

```console
$ python examples/tools/make_conflation.py names ./conflation
normalised 818 :OsmPoi names
normalised 5117 :Place names
scored 22696 candidate pairs
```

Exactly what it does:

- `nameNorm` on each node: Unicode NFKD with combining marks dropped (`é` → `e`); lower
  case; `&` → ` and `; apostrophes removed; every run of characters other than `a-z` and
  `0-9` becomes one space; ends trimmed.
- `nameSim` on each `CANDIDATE`: the Sørensen-Dice coefficient of the two normalised
  names' character bigrams, spaces removed first, each bigram counted as often as it occurs
  (twice the number shared, over the number in both), rounded to four decimals. `starbucks`
  against `starbucks coffee company` is 0.5517.

```cypher
MATCH (:OsmPoi)-[c:CANDIDATE]->(:Place)
RETURN toInteger(c.nameSim * 10) / 10.0 AS nameSim, count(*) AS pairs ORDER BY nameSim
```

| nameSim | 0 | 0.1 | 0.2 | 0.3 | 0.4 | 0.5 | 0.6 | 0.7 | 0.8 | 0.9 | 1 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| pairs | 16,028 | 4,597 | 1,082 | 256 | 108 | 94 | 56 | 47 | 43 | 18 | 367 |

## 4. Matching is a query

```console
$ python examples/tools/make_conflation.py match ./conflation
818 named OpenStreetMap points, 5117 Overture places, 22696 candidate pairs, 550 passing
accepted 536 as SAME_AS (116 by leading words, 420 by name)
for review: 45 similar name, 14 taken
house numbers: 507 accepted pairs have one on both sides, 477 agree
```

`match` only runs Cypher. First, which candidates pass: on the name alone at 0.8, or at 0.4
when one name is the other followed by more words (`matta` and `matta cafe bar`).

```cypher
MATCH (o:OsmPoi)-[c:CANDIDATE]->(p:Place)
WITH c, (p.nameNorm STARTS WITH o.nameNorm + ' ' OR o.nameNorm STARTS WITH p.nameNorm + ' ') AS leading
SET c.passes = CASE WHEN c.nameSim >= 0.8 THEN 'name'
                    WHEN c.nameSim >= 0.4 AND leading THEN 'leading words' ELSE null END
```

Then a passing candidate is accepted when nothing beats it at either end (more alike, then
nearer, then the lower key), which makes the matching one to one:

```cypher
MATCH (o:OsmPoi)-[c:CANDIDATE]->(p:Place) WHERE c.passes IS NOT NULL
OPTIONAL MATCH (o)-[b:CANDIDATE]->(q:Place) WHERE b.passes IS NOT NULL AND
  (b.nameSim > c.nameSim OR (b.nameSim = c.nameSim AND b.distanceM < c.distanceM)
   OR (b.nameSim = c.nameSim AND b.distanceM = c.distanceM AND q.key < p.key))
WITH o, c, p, count(b) AS better WHERE better = 0
OPTIONAL MATCH (q:OsmPoi)-[b:CANDIDATE]->(p) WHERE b.passes IS NOT NULL AND
  (b.nameSim > c.nameSim OR (b.nameSim = c.nameSim AND b.distanceM < c.distanceM)
   OR (b.nameSim = c.nameSim AND b.distanceM = c.distanceM AND q.key < o.key))
WITH o, c, p, count(b) AS better WHERE better = 0
MERGE (o)-[s:SAME_AS]->(p)
SET s.rule = c.passes, s.nameSim = c.nameSim, s.distanceM = c.distanceM
```

536 of the 818 named points (66 %) are matched, to 536 of the 5,117 Overture places (10 %).
362 pairs have the same normalised name, 58 pass on the name below 1 and 116 on leading
words. The two points of a pair are 11.1 m apart on average; 316 pairs are within 10 m and
491 within 25 m.

By what the OpenStreetMap point is, for the kinds with at least 15 named points:

| kind | named points | matched | |
| --- | --- | --- | --- |
| restaurant | 103 | 81 | 79 % |
| company | 47 | 17 | 36 % |
| cafe | 45 | 33 | 73 % |
| clothes | 39 | 29 | 74 % |
| bar | 38 | 33 | 87 % |
| hairdresser | 31 | 22 | 71 % |
| beauty | 29 | 21 | 72 % |
| artwork | 28 | 2 | 7 % |
| bicycle_rental | 21 | 4 | 19 % |
| fast_food | 17 | 10 | 59 % |
| furniture | 16 | 14 | 88 % |

By where the Overture place came from: 389 of Meta's 2,406 (16.2 %), 59 of Microsoft's 609
(9.7 %), 26 of Foursquare's 542 (4.8 %), 54 of BrightQuery's 1,500 (3.6 %).

A sample of what was accepted, lowest score first within each rule:

| OpenStreetMap | Overture | nameSim | m | rule |
| --- | --- | --- | --- | --- |
| Creo | creo chocolate | 0.4 | 4 | leading words |
| Vacasa | Vacasa - Portland Office | 0.4167 | 9 | leading words |
| Swagat | Swagat Indian Cuisine | 0.4348 | 9 | leading words |
| FYI | FYI Salon | 0.4444 | 5 | leading words |
| Starbucks | Starbucks Coffee Company | 0.5517 | 2 | leading words |
| Parachute | Parachute Home | 0.8 | 2 | name |
| Steven Smith Teamaker | Smith Teamaker | 0.8 | 6 | name |
| Kingston Bar and Grill | Kingston Sports Bar & Grill | 0.8095 | 6 | name |
| Budd + Finn | Budd and Finn | 0.8235 | 7 | name |
| Stacatto Gelato | Staccato Gelato | 0.9231 | 7 | name |

## 5. Check it with what the matcher did not read

Addresses took no part in the matching. An OpenStreetMap house number against the first
word of Overture's address line:

```cypher
MATCH (o:OsmPoi)-[s:SAME_AS]->(p:Place)
WITH o.`addr:housenumber` AS osm, split(p.address, ' ')[0] AS overture
RETURN count(*) AS accepted,
       sum(CASE WHEN osm IS NOT NULL AND overture IS NOT NULL THEN 1 ELSE 0 END) AS bothHaveOne,
       sum(CASE WHEN osm = overture THEN 1 ELSE 0 END) AS agree,
       sum(CASE WHEN osm <> overture THEN 1 ELSE 0 END) AS differ
```

| accepted | bothHaveOne | agree | differ |
| --- | --- | --- | --- |
| 536 | 507 | 477 | 30 |

94 % agree. I read the 30 that differ. The names agree in every one. 3 differ only in how
the number is written (`1427` and `1427B`; `1230B` and `1230 … B`; an address line that
starts with a building's name). 13 give another number on the same street (Sisters Coffee
Company at 1325 and at 1235 NW Marshall). 9 give another street (Blu Dot at 239 NW 13th
Avenue and at 1308 NW Everett Street). 4 have an Overture address in another part of the
city while its point is here (Above Grnd Coffee, THAIRAPY PDX, Fresh Faces Rx, Wild Salmon
Center). One pairs Transition Projects Resource Center with Transition Projects a block
away. So a differing house number here mostly marks a disagreement about the address, not
a wrong match. None of this was checked on the street.

## 6. What the rule got wrong, found by traversal

A passing candidate that lost an end to another match is stored as `REVIEW {reason:
'taken'}`. One hop from each shows who took what:

```cypher
MATCH (o:OsmPoi)-[r:REVIEW {reason: 'taken'}]->(p:Place)
OPTIONAL MATCH (winner:OsmPoi)-[:SAME_AS]->(p)
OPTIONAL MATCH (o)-[:SAME_AS]->(got:Place)
RETURN o.name AS osmPoint, coalesce(o.amenity, o.shop) AS kind, p.name AS wanted,
       round(r.distanceM) AS metres, coalesce(winner.amenity, winner.shop) AS wentToThe,
       got.name AS matchedInstead ORDER BY osmPoint, metres
```

| osmPoint | kind | wanted | metres | wentToThe | matchedInstead |
| --- | --- | --- | --- | --- | --- |
| Be Smooth | beauty | Be Smooth | 7 | | Be Smooth |
| Fantasy | erotic | Fantasy For Adults Only | 11 | | FANTASY Downtown |
| Joe's Cellar Cafe | restaurant | Joe's Cellar | 11 | pub | |
| Ken's Artisan Bakery Annex | bakery | Ken's Artisan Bakery | 21 | bakery | |
| Mox Boarding House | restaurant | Mox Boarding House | 22 | games | |
| Posh Baby | baby_goods | Posh Baby | 7 | | Posh Baby |
| Safeway | supermarket | Safeway | 26 | pharmacy | |
| Safeway | pharmacy | SAFEWAY #2790 | 42 | | Safeway |
| Safeway | pharmacy | ATM Safeway | 45 | | Safeway |
| Safeway | supermarket | SAFEWAY #2790 | 48 | | |
| U.S. Bank | atm | U.S. Bank ATM | 11 | | US Bank |
| U.S. Bank | bank | US Bank | 15 | atm | |
| U.S. Bank | bank | U.S. Bank ATM | 23 | | |
| Walgreens | pharmacy | Walgreens Pharmacy | 21 | | ATM Walgreens |

Three accepted matches are wrong, and the table shows each: Overture's Safeway went to the
pharmacy counter's node because it is 7 m nearer than the supermarket's, which is left with
nothing; US Bank went to the cash machine's node and not the branch's; and the Walgreens
pharmacy got "ATM Walgreens" (0.84 on the name) over "Walgreens Pharmacy" (0.67). The same
table shows two places Overture holds twice (Be Smooth, Posh Baby) and two that
OpenStreetMap maps as two nodes (Mox Boarding House, Joe's Cellar).

I also read all 174 accepted pairs whose names are not identical. Besides Walgreens, six
are doubtful: KeyBank with "KeyBank ATM", and five where one record is a part or an office
of the other (Fred Meyer Pharmacy with Fred Meyer; the leasing offices of Kearney Plaza and
The Wyatt with the buildings; Aveda Institute with Aveda; Transition Projects Resource
Center with Transition Projects). The 362 pairs with identical names were not read one by
one, only where the address check or the `taken` queue pointed at them.

## 7. What is left for a person

```cypher
MATCH (o:OsmPoi) WHERE o.name IS NOT NULL
OPTIONAL MATCH (o)-[s:SAME_AS]->(:Place)
OPTIONAL MATCH (o)-[r:REVIEW]->(:Place)
WITH o, count(DISTINCT s) AS matched, count(DISTINCT r) AS queued
RETURN CASE WHEN matched > 0 THEN 'matched' WHEN queued > 0 THEN 'for review'
            ELSE 'nothing close in name' END AS state, count(o) AS points ORDER BY points DESC
```

| state | points |
| --- | --- |
| matched | 536 |
| nothing close in name | 232 |
| for review | 50 |

The queue is 59 pairs: the 14 above, and 45 with the reason `similar name`, the best
candidate (at least 0.5, not passing) of a point that matched nothing. 37 of those 45 share
a house number, which is where a reviewer would start. Reading them, most are the same
place under a name the rule could not join, and some are not:

| OpenStreetMap | Overture | nameSim | m | same house number |
| --- | --- | --- | --- | --- |
| 23rd Avenue Bottle Shop | McMenamins 23rd Ave Bottle Shop | 0.7556 | 7 | yes |
| Kaliedo Coffee | Kaleido Coffee | 0.75 | 11 | yes |
| Ringlers Pub | McMenamins Ringlers Pub | 0.6667 | 28 | yes |
| Pearl Hardware | Ace Hardware | 0.6364 | 10 | yes |
| Dorio Greek Taverna | Dorio Cafe & Taverna | 0.5882 | 14 | yes |
| Zab Pinto | Zabpinto Thai Kitchen | 0.56 | 7 | yes |
| St. Honoré | Saint Honore Bakery | 0.5217 | 6 | yes |
| Hal’s Café | Zeus Café | 0.5714 | 7 | yes |
| Allure Travel | Ustravel | 0.5556 | 9 | yes |
| The Black Gallery | Hap Gallery | 0.5217 | 14 | yes |
| PDX Contemporary Art | Holding Contemporary | 0.6286 | 44 | no |

The 232 with nothing close are mostly things Overture does not list: 30 companies, 25
works of public art, 17 bike-share docks.

## Notes

- **What the numbers are not.** There is no ground truth here. 94 % agreement on house
  numbers and a reading of 174 pairs say the accepted matches are mostly right; they do not
  give a precision. Recall is unknown: an Overture place with no match may be missing from
  OpenStreetMap, mapped there as a building outline (which `osm-to-graph` does not read as
  a point of interest), or opened after the snapshot.
- **The thresholds** (0.8, 0.4 with leading words, 0.5 for the queue) were chosen by
  looking at this area's pairs. They are parameters of `make_conflation.py`, not findings.
- **Bigram similarity drops fast when one name adds words**: "Chase" against "Chase Bank"
  is 0.67, which is why the leading-words rule exists. Neither rule can tell a brand's
  branch from the brand's cash machine; comparing the OpenStreetMap kind with the Overture
  category would, and is not done here.
- **Not built.** A review mode in the app: stepping through the `REVIEW` pairs, seeing the
  two records side by side with their rivals, and recording a decision. Nothing here writes
  one; a reviewer today reads the tables above.
- The store is 8,773 nodes and 27,366 relationships (2,115 `OsmPoi`, 5,117 `Place`, 1,538
  `Junction`, three run records; 22,696 `CANDIDATE`, 4,075 `SEGMENT`, 536 `SAME_AS`, 59
  `REVIEW`); its pack is 1.7 MB. The build, the download aside, takes about 17 s.
