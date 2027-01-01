"""From an upstream parcel file to normalised GeoParquet, one stage at a time.

`README.md` beside this file is the guide; `parcels/schema/` is the contract. Every stage
is a function that reads and writes files under a work directory and returns its report.
"""
