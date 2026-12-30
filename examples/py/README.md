# spatially-relate

Python helpers for reading a [spatially-relate](https://github.com/johnymontana/spatially-relate)
store, a [Relate](https://github.com/relatedb/relate) graph whose nodes carry
geometry. Turn stored features into GeoDataFrames, street networks,
timetables and Arrow tables, or show them on a notebook map.

```sh
pip install "spatially-relate[geo]"
```

```python
import relate
import spatially_relate as sr

conn = relate.connect("./pdx", read_only=True)
places = sr.layer(conn, "Place")            # GeoDataFrame
near = sr.relationships(conn, "NEAR")       # GeoDataFrame of lines
```

Reading a store needs only `relate-db`, which installs with this package.
Extras add the rest: `geo` for GeoPandas and NetworkX, `arrow` for Arrow
columns, `widget` for the map widget and `exchange` for GeoParquet snapshots.

`run`, `routes` and `isochrones` call the `relate` CLI and need the
[Relate extensions](https://github.com/johnymontana/spatially-relate/blob/main/docs/native-releases.md#install-a-release).

The [example notebooks](https://johnymontana.github.io/spatially-relate/)
use these helpers.
