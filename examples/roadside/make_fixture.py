"""From the repository root with pyarrow 27.0.0. All coordinates are synthetic."""
import json
import struct
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq

out = Path(__file__).parent / 'public'
source = pq.ParquetFile('fixtures/overture/buildings.parquet')
schema = source.schema_arrow
geo = json.loads(source.metadata.metadata[b'geo'])
geo['columns']['geometry'].pop('bbox', None)
rows = []


def ring(x, y, width, height):
    return [(x, y), (x+width, y), (x+width, y+height), (x, y+height), (x, y)]


def building(name, exterior, *holes):
    geometry = struct.pack('<BII', 1, 3, len(holes)+1)
    for coords in (exterior, *holes):
        geometry += struct.pack('<I', len(coords))
        geometry += b''.join(struct.pack('<dd', x, y) for x, y in coords)
    xs, ys = zip(*exterior)
    rows.append(dict(id=name, geometry=geometry, names={'primary':name}, height=8.,
                     bbox=dict(xmin=min(xs), xmax=max(xs), ymin=min(ys), ymax=max(ys)),
                     theme='buildings', type='building', version=1))


building('long', ring(-122.6804, 45.5207, .0002, .002))
building('shared', ring(-122.6802, 45.5197, .0004, .0002),
         ring(-122.6801, 45.51975, .0002, .0001)[::-1])
building('distant', ring(-122.66, 45.52, .0002, .0002))
table = pa.Table.from_pylist(rows, schema=schema).replace_schema_metadata({'geo':json.dumps(geo)})
pq.write_table(table, out / 'buildings.parquet', compression='zstd', row_group_size=1)
