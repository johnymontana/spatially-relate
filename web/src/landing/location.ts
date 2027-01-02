/** Camera shortcuts only. The live loader treats them like any typed coordinate. */
const destinations: [string, number, number][] = [
  ["Portland, OR", 45.519, -122.6783],
  ["Madison, WI", 43.0742, -89.3858],
  ["New York", 40.722, -73.998],
  ["London", 51.5135, -0.1325],
  ["Tokyo", 35.6595, 139.7005],
  ["Paris", 48.8566, 2.3522],
  ["Mexico City", 19.4194, -99.1617],
  ["Sydney", -33.8699, 151.2074],
  ["Cape Town", -33.9229, 18.4197],
];

type Hit = { display_name: string; lon: string; lat: string };
const el = (id: string) => document.getElementById(id)!;
export function locations(jump: (lon: number, lat: number) => void) {
  const dialog = el("locator") as HTMLDialogElement;
  const query = el("query") as HTMLInputElement;
  const hits = el("hits"),
    status = el("search-status");
  const cache = new Map<string, Hit[]>();
  let pending: AbortController | undefined;
  let next = 0;
  let label: { name: string; caption: string } | undefined;
  function visit(name: string, lat: number, lon: number, caption = name.split(",")[0]) {
    if (
      !Number.isFinite(lat) ||
      !Number.isFinite(lon) ||
      Math.abs(lat) > 85.0511 ||
      Math.abs(lon) > 180
    ) {
      status.textContent = "Use a latitude between −85 and 85 and a longitude between −180 and 180.";
      return;
    }
    dialog.close();
    label = { name, caption };
    jump(lon, lat);
  }
  function choice(name: string, lat: number, lon: number) {
    const button = document.createElement("button");
    button.textContent = name;
    button.onclick = () => visit(name, lat, lon);
    return button;
  }
  for (const point of destinations) el("destinations").append(choice(...point));
  function clear() {
    pending?.abort();
    pending = undefined;
    hits.replaceChildren();
    status.textContent = "";
  }
  el("location").onclick = () => {
    clear();
    query.value = "";
    dialog.showModal();
  };
  dialog.onclose = clear;
  query.oninput = clear;
  el("search-form").onsubmit = async (e) => {
    e.preventDefault();
    const text = query.value.trim();
    if (!text) return;
    clear();
    const coords = text.match(/^([+-]?\d+(?:\.\d+)?)\s*[, ]\s*([+-]?\d+(?:\.\d+)?)$/);
    if (coords) return visit(text, Number(coords[1]), Number(coords[2]), text);
    const key = text.toLowerCase();
    let results = cache.get(key);
    if (!results) {
      if (Date.now() < next) {
        status.textContent = "Please wait a moment before searching again.";
        return;
      }
      const controller = new AbortController();
      pending = controller;
      next = Date.now() + 1100;
      status.textContent = "Searching…";
      const timer = setTimeout(() => controller.abort(), 12000);
      try {
        // User-submitted queries only, no autocomplete or background geocoding.
        const response = await fetch(
          "https://nominatim.openstreetmap.org/search?format=jsonv2&limit=5&q=" +
            encodeURIComponent(text),
          { signal: controller.signal, credentials: "omit" },
        );
        if (!response.ok) throw Error();
        const data = await response.json();
        if (!Array.isArray(data)) throw Error();
        if (controller !== pending) return;
        results = data;
        cache.set(key, results);
      } catch {
        if (controller === pending)
          status.textContent = "Search is unavailable. Enter latitude, longitude or use the map.";
        return;
      } finally {
        clearTimeout(timer);
      }
    }
    status.textContent = results.length
      ? "Choose a result"
      : "No results. Try another name or enter latitude, longitude.";
    for (const item of results)
      hits.append(choice(item.display_name, Number(item.lat), Number(item.lon)));
  };
  return {
    reset: () => visit(...destinations[0]),
    /** A city that the published parcels cover. */
    parcels: () => visit(...destinations[1]),
    selected: () => {
      el("location-name").textContent = label?.caption ?? "Drawn area";
      el("location").title = (label?.name ?? "Drawn area") + " · Search worldwide";
      label = undefined;
    },
  };
}
