#!/bin/sh
# Keep the complete Natural Earth layer. The published pack leaves
# Antarctica, which has no land neighbour, out of both sides of the join.
set -eu
relate run geo-enrich --from Country --predicate touches --props sharedBoundaryM \
  --from-where "n.key <> 'ATA'" --to-where "n.key <> 'ATA'" -d "$1"
