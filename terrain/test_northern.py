import base64
from io import BytesIO
import json
import unittest
from unittest.mock import patch
from PIL import Image
from .northern import classify, forest_class, LABELS, sentinel, trail_display, validate_scene


def png(size, colour, gap=False):
    image = Image.new("RGBA", (size, size), (colour, 0, 0, 255))
    if gap:
        image.putpixel((0, 0), (0, 0, 0, 0))
    out = BytesIO()
    image.save(out, "PNG")
    return out.getvalue()


def legend(names=LABELS):
    items = [dict(label=k, imageData=base64.b64encode(png(2, i)).decode())
             for i, k in enumerate(names)]
    return json.dumps(dict(layers=[dict(legend=items)]))


class Regional(unittest.TestCase):
    def test_consensus(self):
        self.assertEqual(classify(legend(), png(11, 1)), "Corporate")
        self.assertIsNone(classify(legend(), png(11, 1, gap=True)))
        self.assertIsNone(classify(legend(), png(11, 200)))
        with self.assertRaises(ValueError):
            classify(legend(LABELS[:-1]), png(11, 0))
        with self.assertRaises(ValueError):
            forest_class(675000, 5150000, 26911, lambda url: b'{}')

    def test_tci(self):
        with self.assertRaises(ValueError):
            sentinel("../private", [], 26911)
        bands = [dict(type="Byte", noDataValue=0, colorInterpretation=k)
                 for k in ("Red", "Green", "Blue")]
        grid = dict(geoTransform=[0, 10, 0, 100, 0, -10], bands=bands)
        validate_scene(grid)
        bands.reverse()
        with self.assertRaises(ValueError):
            validate_scene(grid)

    def test_display(self):
        with patch("terrain.vectors.arcgis", return_value={"unsupported": []}) as call:
            out = trail_display([0, 0, 30, 30], 26911, fetch=lambda s: s)
            self.assertEqual(out["geometryMode"], "server-densified")
            self.assertEqual(call.call_args.kwargs["fetch"]("?returnTrueCurves=true"),
                             "?returnTrueCurves=false")
