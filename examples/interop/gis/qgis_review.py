"""Build or exercise an offline QGIS project using the QGIS interpreter."""

import argparse
import os
from pathlib import Path
import shutil

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
from qgis.core import (
    Qgis,
    QgsVariantUtils,
    QgsApplication,
    QgsProject,
    QgsVectorLayer,
    QgsRelation,
    QgsFillSymbol,
    QgsGeometry,
    QgsReferencedRectangle,
)


def build(folder):
    project = QgsProject.instance()
    path = folder / "review.qgs"
    if path.exists():
        raise FileExistsError(path)
    project.setFileName(str(path))
    project.setFilePathStorage(Qgis.FilePathType.Relative)
    layers = {}
    for name in ["District", "Building", "relationships"]:
        layer = QgsVectorLayer(f"{folder / 'review.gpkg'}|layername={name}", name, "ogr")
        if not layer.isValid():
            raise ValueError("Failed to open " + name)
        if name != "relationships":
            layer.setDisplayExpression('"name"')
            colors = (
                ("227,240,247", "47,99,128") if name == "District" else ("249,177,70", "117,57,11")
            )
            layer.renderer().setSymbol(
                QgsFillSymbol.createSimple(
                    {"color": colors[0], "outline_color": colors[1], "outline_width": "0.35"}
                )
            )
        layer.setReadOnly(name != "Building")
        project.addMapLayer(layer)
        layers[name] = layer
    project.setCrs(layers["Building"].crs())
    project.viewSettings().setDefaultViewExtent(
        QgsReferencedRectangle(layers["District"].extent(), project.crs())
    )
    for label, column in [("Building", "sourceKey"), ("District", "targetKey")]:
        rel = QgsRelation()
        rel.setId("links-" + label)
        rel.setName("Directed links for " + label)
        rel.setReferencedLayer(layers[label].id())
        rel.setReferencingLayer(layers["relationships"].id())
        rel.addFieldPair(column, "key")
        assert rel.isValid()
        project.relationManager().addRelation(rel)
    if not project.write():
        raise ValueError(project.error())
    project.clear()


def exercise(folder, target):
    # Copy before opening. Never edit the original review package in this test.
    shutil.copytree(folder, target)
    project = QgsProject.instance()
    assert project.read(str(target / "review.qgs"))

    def get(name):
        return project.mapLayersByName(name)[0]

    buildings = get("Building")
    assert buildings.isValid() and buildings.crs().authid() == "EPSG:4326"
    assert Path(buildings.source().split("|")[0]).resolve() == (target / "review.gpkg").resolve()
    assert len(get("District").dataProvider().fields()) > 1
    features = {f["key"]: f for f in buildings.getFeatures()}
    big = features["9007199254740993"]
    assert big["name"] == "École" and QgsVariantUtils.isNull(big["height"])
    assert features["007"]["height"] == 0
    assert len(big.geometry().asMultiPolygon()[0]) == 2
    assert len(features["007"].geometry().asMultiPolygon()) == 2
    rel = project.relationManager().relation("links-Building")
    assert rel.isValid()
    assert sorted(f["key"] for f in rel.getRelatedFeatures(big)) == [
        "001",
        "002",
        "zone/9007199254740993/west",
    ]
    assert get("relationships").featureCount() == 6
    assert buildings.startEditing()
    moved = QgsGeometry(big.geometry())
    assert int(moved.translate(0.01, 0)) == 0
    assert buildings.changeGeometry(big.id(), moved)
    assert buildings.changeAttributeValue(
        big.id(), buildings.fields().indexFromName("name"), "École Est"
    )
    # One omission and one separately authorized deletion.
    for k in ("008", "009"):
        assert buildings.deleteFeature(features[k].id())
    assert buildings.commitChanges(), buildings.commitErrors()
    project.clear()
    print(
        "QGIS",
        Qgis.QGIS_VERSION,
        "verified both layers, directed relationships, hole, multipart and edits",
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("source", type=Path)
    parser.add_argument("--exercise", type=Path)
    args = parser.parse_args()
    QgsApplication.setPrefixPath(os.environ.get("QGIS_PREFIX_PATH", "/usr"), True)
    app = QgsApplication([], False)
    app.initQgis()
    try:
        build(args.source.resolve())
        if args.exercise:
            exercise(args.source.resolve(), args.exercise.resolve())
    finally:
        app.exitQgis()
