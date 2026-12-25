"""Tiny anonymous STAC items matching Overture's collections.parquet schema."""
from pathlib import Path
import pyarrow as pa
import pyarrow.parquet as pq

rows = []
for kind, item, bbox in [
    ('building', 'a', (-123., 45., -122., 46.)),
    ('building', 'b', (-120., 30., -119., 31.)),
    ('building', 'c', (-122., 46., -121., 47.)),
    ('building', 'd', None),
    ('segment', 'a', (-123., 45., -122., 46.)),
    ('connector', 'b', (-122.68, 45.519, -122.67, 45.53)),
]:
    theme = 'buildings' if kind == 'building' else 'transportation'
    prefix = 'https://overturemaps-us-west-2.s3.us-west-2.amazonaws.com/release/2000-01-01.0'
    url = f'{prefix}/theme={theme}/type={kind}/{item}.parquet'
    rows.append(dict(collection=kind,assets=dict(aws=dict(href=url),azure=dict(href='https://unused.invalid')),
                     bbox=dict(zip(['xmin','ymin','xmax','ymax'],bbox)) if bbox else None))
pq.write_table(pa.Table.from_pylist(rows),Path(__file__).with_name('collections.parquet'))
