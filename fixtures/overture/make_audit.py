"""Extend the synthetic network with a closed road and an unsupported turn."""
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq

root = Path(__file__).parent
table = pq.ParquetFile(root / "transportation/type=segment/part-00000.parquet").read()
rows = table.to_pylist()
rows[0]["access_restrictions"] = [{"access_type": "denied"}]
table = pa.Table.from_pylist(rows, schema=table.schema)
table = table.append_column("version", pa.array([3] * len(rows)))
turns = [[{"type": "no_left_turn"}]] + [None] * (len(rows) - 1)
pq.write_table(table.append_column("prohibited_transitions", pa.array(turns)),
               root / "audit.parquet", compression="NONE")
