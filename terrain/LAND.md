# Public land and hydrography windows

Use `terrain.land.survey` during preparation. It reuses the ArcGIS ID pager in `terrain.vectors`, with a fixed catalog and public field lists. With Python 3.13, pyproj 3.8.0 and Shapely 2.2.0 installed, this command checks the adapter without making any service requests.

```sh
python3 -B -m unittest terrain.test_land terrain.test_vectors
```

## Example

This example contacts a public service. Save the complete record for subsequent offline builds.

```python
from terrain.land import project_records, survey

record = survey("fs-wilderness", [-114.65, 46.28, -114.60, 46.32], 4326)
for attributes, full, display, repaired in project_records(record, 26911, tolerance=6):
    print(attributes["wildernessname"], full.area, repaired)
```

## Inputs and outputs

* `fs-ownership`, `fs-wilderness`, `fs-aquatic` and `fs-terrestrial` use USDA Forest Service public map services. `id-sma` uses BLM Idaho Surface Management Agency. `dispatch` uses the public national dispatch map. `3dhp-edh` checks USGS elevation-derived hydrography work units. `nhd-flow` and `nhd-water` read legacy large-scale USGS NHD features. Check individual editions and terms before any release.
* Each survey specifies the envelope and its EPSG code. Page by sorted object ID with a ceiling of 100 records per page and 10,000 per window. Exact counts, membership, native CRS and delivery fields must match. When the service publishes no edit stamp we compare two content scans. The metadata digest excludes only `drawingInfo` because dynamic renderer IDs and display order are not data dependencies. Capture source, envelope, coordinate system, schema, timing and content digests. Upstream edits between reads are possible even with these checks.
* A successful empty result has zero records. Network or validation failures raise exceptions and require an unknown coverage state or a rejected build. No redirects, URL arguments or credentials from users are accepted. No owner or contact attributes are requested.
* Use a projected metric destination. Keep original IDs and dates. The first shape in each pair is the projected intersection with the survey footprint, without simplification or rounding. The second shape is a display-only copy. Survey footprints densify transformed edges. A rectangular source query can include features outside the final intersection. Keep the input count separate from the regional count.
* Ring self-contacts normally raise. Only after source review, enable `allow_touching=True` to reconstruct noded linework with GEOS odd/even parity. Require valid polygon output conserving Esri signed area within 1 part in 10¹². Preserve the repair flag for review. Mixed and boundary-only clipped shapes require separate review.
* `intersections(left, right)` joins two stable-key geometry dictionaries in the same projected frame. Boundary contacts survive, as do overlapping candidates. Empty hit lists cannot demonstrate access or grant permission.
