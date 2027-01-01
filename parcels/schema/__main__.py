"""`python3 -m parcels.schema` rewrites the generated tables of parcel.md."""

from . import HERE, rendered_reference

path = HERE / "parcel.md"
path.write_text(rendered_reference(path.read_text(encoding="utf-8")), encoding="utf-8")
