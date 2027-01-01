#!/bin/sh
# Join the complete Natural Earth layer. Antarctica takes part and has no
# land neighbour, so it adds no relationship.
set -eu
relate run geo-enrich --from Country --predicate touches --props sharedBoundaryM -d "$1"
