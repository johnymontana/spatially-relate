import type { Kind } from "./model";

export const colors = {
  cafe: "#7950ed",
  other: "#827198",
  food: "#f58343",
  shop: "#3884ed",
  park: "#12b094",
  address: "#c44591",
  building: "#367189",
  parcel: "#a9761b",
  green: "#69a333",
  stop: "#e6545b",
  junction: "#5262bf",
  cell: "#179aaf",
  reach: "#06805b",
  route: "#df327c",
};
export const kinds: Record<Kind, string> = {
  cafe: "Cafés",
  other: "Other",
  food: "Restaurants",
  shop: "Shops",
  park: "Parks",
  address: "Addresses",
  building: "Buildings",
  parcel: "Parcels",
  green: "Green spaces",
  stop: "Transit stops",
  junction: "Junctions",
  cell: "H3 cells",
  reach: "Isochrones",
  route: "Routes",
};

const paths = {
  palette:
    '<path d="M21 12a9 9 0 1 0-9 9c2.8 0 2.8-2.5 2.4-3.4-.8-1.7-.1-3.6 2.1-3.6h2c1.7 0 2.5-.7 2.5-2z"/><path d="M7 10h.1M11 7h.1M16 9h.1M7 15h.1" stroke-width="3"/>',
  spatial:
    '<path d="M6 3 2 15l13 6 7-10z" stroke-dasharray="2 3"/><circle cx="7" cy="12" r="2"/><circle cx="12" cy="9" r="2"/><circle cx="15" cy="15" r="2"/>',
  clusters: '<circle cx="7" cy="7" r="4"/><circle cx="17" cy="9" r="4"/><circle cx="10" cy="17" r="4"/>',
  unfold:
    '<path d="M5 3h5M3 5v5M14 3h5M21 5v5M3 14v5M5 21h5M21 14v5M14 21h5"/><circle cx="12" cy="12" r="4"/>',
  download: '<path d="M12 3v12M7 10l5 5 5-5M4 15v5h16v-5"/>',

  search: '<circle cx="10" cy="10" r="7"/><path d="m15 15 6 6"/>',
  other: '<path d="M20 10c0 5-8 12-8 12S4 15 4 10a8 8 0 1 1 16 0"/><circle cx="12" cy="10" r="2.5"/>',
  layers: '<path d="m2 7 10-5 10 5-10 5zM2 12l10 5 10-5M2 17l10 5 10-5"/>',
  process:
    '<path d="M3 6h5m4 0h9M3 18h9m4 0h5M3 12h11m4 0h3"/><circle cx="10" cy="6" r="2"/><circle cx="16" cy="12" r="2"/><circle cx="14" cy="18" r="2"/>',
  copy: '<rect x="8" y="8" width="13" height="13" rx="2"/><path d="M4 16H3V3h13v1"/>',
  list: '<path d="M3 6h2m4 0h12M3 12h2m4 0h12M3 18h2m4 0h12"/>',
  building: '<path d="M5 21V3h14v18zm4-14h1m4 0h1m-6 4h1m4 0h1m-5 10v-5h4v5"/>',
  parcel: '<path d="M3 5 20 3l1 17-17 1zM12 4l1 16M3.5 12l17-1"/>',
  address: '<path d="m2 11 10-9 10 9m-17-2v12h5v-6h4v6h5V9"/>',
  green: '<path d="M5 19C-2 2 14 7 21 2c0 12-3 22-16 17zm-2 3 12-12"/>',
  stop: '<rect x="5" y="3" width="14" height="16" rx="3"/><path d="M5 12h14m-11 4h1m6 0h1m-9 3v2m10-2v2"/>',
  junction: '<path d="M8 3v5H3m18 0h-5V3M8 21v-5H3m18 0h-5v5"/>',
  cell: '<path d="m12 2 9 5v10l-9 5-9-5V7z"/>',
  reach: '<circle cx="12" cy="12" r="9"/><path d="M12 6v6l4 2"/>',
  route:
    '<circle cx="5" cy="6" r="3"/><circle cx="19" cy="18" r="3"/><path d="M8 6h10a3 3 0 0 1 0 6H6a3 3 0 0 0 0 6h10"/>',
  cafe: '<path d="M3 9h14v6a5 5 0 0 1-5 5H8a5 5 0 0 1-5-5zM17 10h1a3 3 0 0 1 0 6h-1M6 3v2m4-2v2m4-2v2"/>',
  shop: '<path d="M4 8h16l1 13H3zM9 10V6a3 3 0 1 1 6 0v4"/>',
  food: '<path d="M7 3v18M3 3v5q0 4 4 4t4-4V3m9 11h-5c0-4 1-9 5-11v18"/>',
  park: '<path d="M12 2 5 11h3l-5 7h18l-5-7h3zM12 18v4"/>',
  map: '<path d="M2 6 9 3l6 3 7-3v15l-7 3-6-3-7 3zM9 3v15m6-12v15"/>',
  graph:
    '<circle cx="6" cy="17" r="3"/><circle cx="10" cy="5" r="3"/><circle cx="19" cy="15" r="3"/><path d="m7 14 2-6m3-1 5 6m-8 4 7-1"/>',
  pin: '<path d="M20 10c0 5-8 12-8 12S4 15 4 10a8 8 0 1 1 16 0"/><circle cx="12" cy="10" r="2.5"/>',
  down: '<path d="m6 9 6 6 6-6"/>',
  pan: '<path d="M8 12V5a1.7 1.7 0 0 1 3.4 0v6-8a1.7 1.7 0 0 1 3.4 0v8-5a1.7 1.7 0 0 1 3.4 0v6-3a1.7 1.7 0 0 1 3.4 0v6a7 7 0 0 1-7 7H13c-3 0-5-2-10-9-1-2 1-4 3-2l2 2"/>',
  box: '<rect x="3" y="4" width="18" height="16" rx="2" stroke-dasharray="4 3"/>',
  polygon:
    '<path d="m6 7 9-3m3 2 2 9m-1 3-9 2m-3-1L4 10"/><circle cx="4" cy="8" r="2"/><circle cx="17" cy="4" r="2"/><circle cx="20" cy="17" r="2"/><circle cx="8" cy="20" r="2"/>',
  reset: '<path d="M3 11a9 9 0 1 1 2 7M3 4v7h7"/>',
  expand: '<path d="M8 3H3v5m13-5h5v5M8 21H3v-5m13 5h5v-5"/>',
  plus: '<path d="M5 12h14m-7-7v14"/>',
  minus: '<path d="M5 12h14"/>',
  center:
    '<circle cx="12" cy="12" r="7"/><circle cx="12" cy="12" r="2"/><path d="M12 5V2m0 20v-3M5 12H2m20 0h-3"/>',
  code: '<path d="m7 6-6 6 6 6m10-12 6 6-6 6M14 3l-4 18"/>',
  close: '<path d="M5 5l14 14M5 19 19 5"/>',
  timer: '<circle cx="12" cy="13" r="8"/><path d="M10 2h4m-2 7v4l3 2m3-8 2-2"/>',
  link: '<circle cx="5" cy="18" r="3"/><circle cx="19" cy="6" r="3"/><path d="m7 16 10-8"/>',
  nodes: '<circle cx="7" cy="6" r="3"/><circle cx="18" cy="10" r="3"/><circle cx="9" cy="18" r="3"/>',
};

export function symbol(name: keyof typeof paths): string {
  return `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths[name]}</svg>`;
}

export function decorate() {
  for (const el of document.querySelectorAll<HTMLElement>("[data-icon]")) {
    el.insertAdjacentHTML("afterbegin", symbol(el.dataset.icon as keyof typeof paths));
  }
}
