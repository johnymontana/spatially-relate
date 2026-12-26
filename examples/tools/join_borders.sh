#!/bin/sh
# Keep the complete Natural Earth layer. Antarctica wraps the pole, so
# exclude it on both sides of the regional WGS 84 topology calculation.
set -eu
relate run geo-enrich --from Country --predicate touches --props sharedBoundaryM \
  --from-where "n.key <> 'ATA'" --to-where "n.key <> 'ATA'" -d "$1"
