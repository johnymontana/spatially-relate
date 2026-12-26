"""Shared catalogue for pre-rendered gallery cards and notebook introductions."""
from dataclasses import dataclass
from html import escape
from pathlib import Path

SITE = Path(__file__).resolve().parent
SOURCES = {
    "tiny": "fixtures · ~90 KiB · project synthetic data",
    "city": "pdx · ~42 MiB · Overture, OSM, TriMet and Metro · mixed provider terms",
    "robot": "warehouse · ~64 KiB · project synthetic data",
    "transfer": "pdx + one-way-out · ~44 MiB · mixed Portland terms and OSM ODbL",
    "field": "local files · under 1 MiB · project synthetic data",
}
PHOTOS = {
    21: "Two road sections pass a long footprint whose centre falls outside the search radius",
    22: "The directed street network used for the return trip",
    23: "Cross section of the bridge and ground along the crossing",
}


@dataclass(frozen=True)
class Lesson:
    title: str
    topic: str
    question: str
    result: str
    caution: str
    preview: str
    source: str = "city"
    runtime: str = "1–3 min"
    network: str = "offline after setup"
    device: str = "CPU"
    cost: str = "no paid model"


LESSONS = [
    Lesson("First queries", "GIS", "Why do 50 nodes have 59 labels?",
           "Trace a building to its zone and count distinct nodes.", "Nine junctions carry two labels each.",
           "50 nodes · 59 memberships", "tiny", "<1 min"),
    Lesson("GeoPandas and Shapely", "GIS", "Does the graph agree with a spatial join?",
           "Compare pairs in both directions.", "Quarantine invalid rings before comparing.",
           "13 pairs · 0 differences", "tiny", "<1 min"),
    Lesson("Lonboard maps", "Maps", "Which streets disappear in a one-way view?",
           "Render each physical street piece once.", "Routing still needs both directed arcs.",
           "63,507 arcs → 32,031 pieces", network="local views after setup", device="WebGL for interaction"),
    Lesson("Folium and contextily", "Maps", "Will the map work without tiles?",
           "Export a standalone figure.", "Web Mercator grid distance stretches this walk.",
           "712 m on Earth · 1,017 m on grid", network="offline figure or optional online tiles"),
    Lesson("H3 and NetworkX", "Networks", "Is a hexagon a good shortcut for a footprint?",
           "Count false matches at different resolutions.", "Small features and grid edges change the error.",
           "H3 resolution 8 vs 10"),
    Lesson("DuckDB and GeoParquet", "GIS", "Can a join cross engines without losing an ID?",
           "Round-trip holes, large keys and missing values.", "Null and zero have different meanings.",
           "3 readers · 2 feature IDs", "tiny", "<1 min", "fetch DuckDB spatial once"),
    Lesson("Cross-domain queries", "GIS", "How many cafés can you actually count?",
           "Separate parcels, places and paths.", "Rows multiply through a shared division.",
           "104 cafés · 736,944 paths"),
    Lesson("Rebuild a dataset", "GIS", "Will a partial update leave a stale link?",
           "Replay a changed edition in a scratch graph.", "A partial source cannot prove deletion.",
           "Update → replay → compare", "tiny", "<1 min"),
    Lesson("Graph on the map", "Maps", "Does a transit arc follow the pavement?",
           "Compare a chord with the walking route.", "Reading a clicked selection requires a live kernel.",
           "503 m chord · 534 m walk", network="online widget and tiles", device="WebGL for interaction"),
    Lesson("A day of transit", "Networks", "Which departures are visible at eight?",
           "Follow a service day in space and time.", "Only a sample of scheduled trips is loaded.",
           "1,000 trips in the sample", network="online basemap", device="WebGL for interaction"),
    Lesson("Network science", "Networks", "Is a busy link the worst one to lose?",
           "Remove links and compare detours.", "Rank depends on the sample and seed.",
           "High rank vs disconnection", runtime="2–10 min"),
    Lesson("A robot’s building", "Field", "Can two robots safely pass?",
           "Test swept occupancy and stagger departures.", "A simulated clearance cannot certify a robot.",
           "3 robots · 1 local frame", "robot", "<1 min"),
    Lesson("Routing lab", "Networks", "Can you reach every point in a walk band?",
           "Compare exact network reach with a hull.", "A barrier can hide inside the polygon.",
           "210 m budget · 271 m detour"),
    Lesson("Arrow all the way", "GIS", "How much data needs to reach the browser?",
           "Page GeoArrow points and join in DuckDB.", "Materializing geometry still costs memory.",
           "2,048 rows per batch", network="fetch DuckDB spatial once", device="WebGL for interaction"),
    Lesson("Hashed lexical search", "Research", "Does a café query find espresso?",
           "Compare three rankings on a small judgement set.", "Word overlap can miss synonyms.",
           "3 rankings · recall at 2", network="offline or optional model download"),
    Lesson("Moving things", "Networks", "What happens when the correct road is missing?",
           "Score a fictional corridor against known traversals.", "Synthetic errors cannot predict field accuracy.",
           "10 intervals · 2 missing", runtime="1–5 min"),
    Lesson("Rasters and streets", "Field", "Is a steep climb real or a rooftop?",
           "Compare GLO-30 and 3DEP windows.", "Surface type and vertical reference both change.",
           "30 m surface vs 10 m terrain", runtime="2–10 min", network="live Copernicus and USGS windows · DEM terms apply"),
    Lesson("An agent with a map", "Research", "Which answers can a tool justify?",
           "Replay a local question and inspect evidence.", "A sample timetable leaves coverage gaps.",
           "4 tools · keyless replay", network="offline or opt-in API", cost="hosted calls can cost money, disabled"),
    Lesson("Spatial benchmark", "Research", "Can the scorer detect a wrong answer?",
           "Check an oracle and null control.", "Model accuracy is unmeasured.",
           "66 questions · 2 controls", cost="paid experiments separate, disabled"),
    Lesson("Street classifier", "Research", "Can a street classifier travel?",
           "Test on another city and across a buffer.", "Random splits share nearby context.",
           "Portland → Paradise", "transfer", "2–15 min", device="CPU · PyTorch + PyG"),
    Lesson("Roadside buildings", "Field", "How many buildings need a visit?",
           "Deduplicate contacts and compare MCP with the CLI.", "A centre can miss a nearby wall.",
           "4 contacts → 2 visits", "field", "<1 min"),
    Lesson("Route rehearsal", "Field", "Can the crew get back after a closure?",
           "Replay a shift including its return.", "A cropped network can conceal a passage.",
           "1,000 m → 1,600 m", "field", "<1 min"),
    Lesson("Reading a crossing", "Field", "When does the sign come into view?",
           "Bracket visibility using a surveyed deck.", "A missing height is unknown.",
           "First clear at 36 m", "field", "<1 min"),
]


def files():
    names = sorted((SITE.parent / "notebooks").glob("[0-9][0-9]-*.qmd"))
    assert [int(path.name[:2]) for path in names] == list(range(1, len(LESSONS)+1))
    return dict(enumerate((path.stem for path in names), 1))


def description(item):
    return (f'<p>{escape(item.result)} {escape(item.caution)}</p>'
            f'<p class="nb-facts">{escape(SOURCES[item.source])}<br>'
            f'Python kernel · {escape(item.runtime)} · {escape(item.device)}<br>'
            f'{escape(item.network)} · {escape(item.cost)}</p>')


def cards():
    parts = ['<div class="nb-gallery">']
    for n, stem in files().items():
        item = LESSONS[n - 1]
        number = f"{n:02d}"
        picture = (f'<img class="nb-thumb" src="thumbs/{number}.jpg" loading="lazy" '
                   f'alt="{escape(PHOTOS[n])}">' if n in PHOTOS else
                   f'<div class="nb-preview">{escape(item.preview)}</div>')
        parts.append(
            f'<article class="nb-card" id="lesson-{number}" data-topic="{item.topic}">'
            + picture + f'<p><span class="nb-number">{number}</span> '
            f'<a href="notebooks/{stem}.html">{escape(item.title)}</a></p>'
            f'<p><strong>{escape(item.question)}</strong></p>{description(item)}'
            f'<p class="nb-links" data-download="{number}"></p></article>')
    parts.append('</div>')
    (SITE / "_cards.md").write_text("```{=html}\n" + "\n".join(parts) + "\n```\n")
