# Regional survey windows

Use `python3 -m unittest terrain.test_northern` without a network. For a live probe with the survey dependencies and GDAL, run the following from the repository root.

```python
from terrain.northern import forest_class, sentinel, trail_display
bounds = [674000, 5148000, 680000, 5157000]
print(forest_class(676807.762, 5151759.513, 26911))
png, credit = sentinel("S2B_11TPM_20240721_0_L2A", bounds, 26911)
print(credit)
print(trail_display(bounds, 26911)["ids"])
```

The [USDA Forest Service model](https://doi.org/10.2737/RDS-2020-0044) compares a point with an 11 by 11 rendered neighbourhood spanning 300 Web Mercator metres. Return a class only for unanimous opaque samples. Never infer title, current use, occupancy or agency authority. The publisher description mentions both 2017 and 2020. Preserve that uncertainty.

Retain the scene ID, transformation, date and [Copernicus notice](https://documentation.dataspace.copernicus.eu/FAQ.html) when using the Sentinel-2 colour window. Use nearest classes separately. Trail paths are provider approximations intended for display only. Keep segment keys and obtain measured geometry separately for decisions.
