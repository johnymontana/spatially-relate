# SPDX-License-Identifier: Apache-2.0
"""Tiny offline pack for the first query of notebook 01.

Install relate-db==1.7.0 and run python first_pair.py. Both synthetic
features and their stored relationship are created in a temporary store.
No geocoding or spatial computation is needed for this traversal.
"""
from pathlib import Path
from tempfile import TemporaryDirectory

import relate


def main():
    with TemporaryDirectory() as folder:
        conn = relate.connect(str(Path(folder) / "synthetic"))
        conn.execute("""
            CREATE (b:Building {key:'b1', name:'Pioneer Tower'}),
                   (z:Zone {key:'z-cx'}), (b)-[:WITHIN]->(z)
        """)
        row = conn.execute("""
            MATCH (b:Building {key:$key})-[:WITHIN]->(z:Zone)
            RETURN b.key AS id, z.key AS zone
        """, {"key": "b1"}).single()
        assert row == {"id": "b1", "zone": "z-cx"}
        print(row)
        conn.close()


if __name__ == "__main__":
    main()
