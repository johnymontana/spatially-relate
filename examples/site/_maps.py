"""Move Quarto's executed Lonboard views into opt-in, self-contained frames."""
import json
from pathlib import Path
import shutil
import sys

SITE = Path(__file__).resolve().parent
PAGES = SITE / "_site" / "notebooks"
OUT = PAGES / "maps"
NPM = SITE.parents[1] / "web" / "node_modules"
VIEWS = {
    "03": ["Building heights and places", "Street access and direction", "Place categories"],
    "14": ["Building heights and place points", "Places per building"],
}
PREFIX = "application/vnd.jupyter.widget-"


def resources():
    OUT.mkdir(exist_ok=True)
    manager = NPM / "@jupyter-widgets" / "html-manager"
    for path in (manager / "dist").iterdir():
        if path.name == "embed-amd.js" or path.suffix in {".woff2", ".woff", ".eot", ".ttf", ".svg"}:
            shutil.copy2(path, OUT)
    shutil.copy2(NPM / "requirejs" / "require.js", OUT)
    shutil.copy2(NPM / "parquet-wasm/esm/parquet_wasm_bg.wasm", OUT)
    shutil.copy2(Path(sys.prefix) / "share/jupyter/nbextensions/anywidget/index.js", OUT / "anywidget.js")
    shutil.copy2(SITE / "_map-controls.js", OUT / "controls.js")


def dependencies(models, root):
    """Follow widget references, including layout, controls, layer tables and buffers."""
    found = {}

    def visit(value):
        if isinstance(value, dict):
            for item in value.values():
                visit(item)
        elif isinstance(value, list):
            for item in value:
                visit(item)
        elif isinstance(value, str) and value.startswith("IPY_MODEL_"):
            key = value[len("IPY_MODEL_"):]
            if key not in found:
                found[key] = models[key]
                visit(found[key]["state"])

    visit("IPY_MODEL_" + root)
    # A browser-side jslink points to the checkbox and layer. Neither
    # endpoint points back to the link itself.
    for key, model in models.items():
        if model["model_name"] == "LinkModel" and all(
            model["state"][end][0].removeprefix("IPY_MODEL_") in found
            for end in ("source", "target")
        ):
            found[key] = model
    return found


def data(value):
    # Never allow a column value to end an HTML script tag.
    return json.dumps(value, separators=(",", ":")).replace("<", r"\u003c")


def split_page(path, names):
    raw = path.read_text()
    if PREFIX + "view+json" not in raw:
        return  # the unexecuted guide build or an already processed page
    from bs4 import BeautifulSoup

    page = BeautifulSoup(raw, "html.parser")
    views = page.find_all("script", type=PREFIX + "view+json")
    if len(views) != len(names):
        raise ValueError(f"Unexpected view count on {path}")
    resources()
    state = json.loads(page.find("script", type=PREFIX + "state+json").string)
    runtime = OUT / "lonboard.js"
    esm = set()
    for widget in state["state"].values():
        model = widget["state"]
        if model.get("_anywidget_id") == "lonboard._map.Map":
            esm.add(model.pop("_esm"))
    if len(esm) != 1:
        raise ValueError(f"Expected one Lonboard runtime on {path}")
    code = esm.pop()
    # Lonboard 0.17 imports parquet-wasm 0.9 via a versioned template literal.
    # Fail the build on upstream changes rather than silently restoring the CDN.
    import re
    pattern = r"`https://cdn[.]jsdelivr[.]net/npm/parquet-wasm@[$][{]([a-zA-Z_$0-9]+)[}]/esm/parquet_wasm_bg[.]wasm`"
    match = re.search(pattern, code)
    decoder = json.loads((NPM / "parquet-wasm/package.json").read_text())["version"]
    if not match or f'{match[1]}="{decoder}"' not in code:
        raise ValueError("Unexpected Lonboard Parquet runtime. Check the decoder version.")
    code = code.replace(match[0], 'new URL("./parquet_wasm_bg.wasm", import.meta.url).href')
    runtime.write_text(code)
    for i, (element, name) in enumerate(zip(views, names), start=1):
        view = json.loads(element.string)
        models = dependencies(state["state"], view["model_id"])
        targets = [k for k, m in models.items() if m["state"].get("_anywidget_id") == "lonboard._map.Map"]
        if len(targets) != 1:
            raise ValueError(f"Expected one map per view on {path}")
        payload = data({**state, "state": models})
        filename = f"{path.name[:2]}-{i}.html"
        (OUT / filename).write_text(f"""<!doctype html>
<html lang="en"><meta charset="utf-8"><title>{name}</title>
<style>body{{margin:0;background:#f5f7f9}}.widget-box{{max-width:100%}}</style>
<body>
<script src="require.js"></script>
<script>require.config({{paths:{{anywidget:"./anywidget"}}}});</script>
<script type="{PREFIX}state+json" id="state">{payload}</script>
<script type="{PREFIX}view+json">{data(view)}</script>
<script>
const tag = document.querySelector("#state");
const models = JSON.parse(tag.textContent);
models.state[{data(targets[0])}].state._esm = new URL("lonboard.js", document.baseURI).href;
tag.textContent = JSON.stringify(models);
</script>
<script src="embed-amd.js"></script>
</body></html>""")
        section = page.new_tag("div", attrs={"class": "notebook-map", "data-src": "maps/" + filename})
        button = page.new_tag("button", type="button", attrs={"aria-expanded": "false"})
        button.string = "Load map · " + name
        section.append(button)
        status = page.new_tag("p", role="status")
        status.string = "Optional interactive map · Requires WebGL. The figure and results remain available above."
        section.append(status)
        element.replace_with(section)
    for tag in page.find_all("script"):
        if (tag.get("type") == PREFIX + "state+json" or
                any(part in tag.get("src", "") for part in ("requirejs@", "html-manager@", "/jquery@")) or
                (tag.string or "").strip().startswith("define('jquery'")):
            tag.decompose()
    page.body.append(page.new_tag("script", src="maps/controls.js", defer=""))
    path.write_text(str(page))
    print(f"{path.name} · {len(raw.encode()):,} → {path.stat().st_size:,} decoded HTML bytes · "
          f"{len(names)} maps sharing {len(code.encode()):,} runtime bytes")


if __name__ == "__main__":
    for number, names in VIEWS.items():
        for path in PAGES.glob(f"{number}-*.html"):
            split_page(path, names)
