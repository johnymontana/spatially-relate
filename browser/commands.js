// Thin adapters for the resources a browser can hand to the Rust packages.
// Flag defaults, validation of combinations, geometry and Cypher stay in Rust.
import * as bridge from "./generated/relate_geo_web.js";
import { commands } from "./generated/commands.js";

const check = {
  string: (x) => typeof x === "string",
  integer: Number.isSafeInteger,
  boolean: (x) => typeof x === "boolean",
  repeatable: (x) => Array.isArray(x) && Array.from(x).every(check.string),
};

export function flagsFor(command, flags) {
  if (!Object.hasOwn(commands, command)) throw new Error("Unknown spatial command: " + command);
  if (!flags || typeof flags !== "object" || Array.isArray(flags)) {
    throw new TypeError("Flags must be an object");
  }
  const args = {};
  for (const [key, value] of Object.entries(flags)) {
    const flag = commands[command].flags.find((entry) => entry.name === key);
    if (!flag) throw new Error(command + ": unknown flag --" + key);
    if (value === undefined) continue;
    if (!check[flag.kind](value)) {
      const kind = flag.kind === "repeatable" ? "array of strings" : flag.kind;
      throw new TypeError(command + ": --" + key + " expects " + kind);
    }
    args[key] = value;
  }
  return args;
}

export async function bytes(value) {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (value instanceof Blob) return new Uint8Array(await value.arrayBuffer());
  throw new TypeError("Expected a File, Blob, ArrayBuffer or Uint8Array");
}

function nameOf(file) {
  const name = file?.webkitRelativePath || file?.name;
  if (!name || typeof name !== "string") throw new TypeError("Each upload needs a file name");
  return name;
}

async function upload(file) {
  return [nameOf(file), await bytes(file instanceof Blob ? file : file.bytes)];
}

async function listOf(files) {
  if (!Array.isArray(files) || !files.length) throw new Error("Expected a nonempty array of files");
  return Promise.all(files.map(upload));
}

function urlOf(input) {
  if (typeof input !== "string" && !(input instanceof URL)) return null;
  let url;
  try {url = new URL(input);} catch {throw Error("Invalid source URL");}
  if (!["http:", "https:", "s3:"].includes(url.protocol) || url.username || url.password) {
    throw new Error("Use a public HTTP(S) or S3 URL without credentials");
  }
  return url.href;
}

function formatOf(name, format) {
  if (format) return format.toLowerCase();
  const suffix = name.split(".").pop().toLowerCase();
  return suffix === "zip" ? "gtfs" : suffix;
}

// Skip excluded Hive partitions before planning reads File bytes. The Rust
// catalog validates the requested types and determines their canonical order.
export function overtureFiles(args, files) {
  if (!Array.isArray(files) || args.parts || !["base", "buildings"].includes(args.theme)) return files;
  const types = args.type?.length ? args.type : args.theme === "buildings" ? ["building"] : [];
  if (!types.length) throw new Error("--theme base needs at least one --type");
  const typeOf = file => /(?:^|\/)type=([^/]+)(?:\/|$)/.exec(nameOf(file))?.[1];
  if (!files.some(typeOf)) return files;
  const selected = files.filter(file => types.includes(typeOf(file)));
  if (!selected.length) throw new Error("No files matched --type " + types.join(", ") + " for --theme " + args.theme);
  return selected;
}

async function overture(db, args, input) {
  if (args.release) {
    if (input != null && !input.polygon) {
      throw new Error("Choose an Overture release or a local/remote extract");
    }
    const {theme, release, bbox, ...rest} = args;
    const polygon = input?.polygon;
    if (polygon?.frame && polygon.frame !== "WGS84") throw Error("Overture requires a WGS84 polygon");
    return bridge.importOverture(db, theme ?? "", release, bbox,
      typeof polygon === "string" ? polygon : JSON.stringify(polygon), JSON.stringify(rest));
  }
  const url = urlOf(input);
  if (url || (!input && args.segments && args.connectors)) {
    if (url) args.PATH_OR_URL = url;
    // The two network parts are URLs only in this branch. Local uploads
    // also support these flags as directory selectors.
    if (args.parts) args.parts = urlOf(args.parts);
    if (args.segments) args.segments = urlOf(args.segments);
    if (args.connectors) args.connectors = urlOf(args.connectors);
    return bridge.importOvertureUrl(db, JSON.stringify(args));
  }
  if (!input) throw new Error("overture-to-graph needs a release, files or a URL");
  const files = input.files ?? (Array.isArray(input) ? input : [input]);
  if (input.files && input.name) args.PATH_OR_URL = input.name;
  return bridge.importOvertureFiles(db, await listOf(overtureFiles(args, files)), JSON.stringify(args));
}

async function parcels(db, args, input) {
  if (!args.release) throw new Error("parcel-to-graph reads a published release. Set release to latest, a release id or an https address");
  if (input != null) {
    const {polygon} = input;
    if (!polygon || args.polygon) throw new Error("parcel-to-graph takes no input but one polygon");
    args.polygon = typeof polygon === "string" ? polygon : JSON.stringify(polygon);
  }
  return bridge.importParcels(db, JSON.stringify(args));
}

async function load(db, command, opts, input) {
  if (!input) throw new Error(command + " needs an input");
  const inspect = command === "geo-inspect";
  const url = urlOf(input);
  if (url) {
    if (inspect) return bridge.inspectControlled(db, url, opts);
    if (command === "geo-import") return bridge.importUrl(db, url, opts);
    throw new Error(command + " expects a local upload. Fetch the file first.");
  }
  const files = Array.isArray(input) ? input : input.files;
  if (files) {
    const list = await listOf(files);
    const name = input.name || "uploads";
    if (command === "gtfs-to-graph") return bridge.importGtfsFiles(db, list, name, opts);
    if (command === "osm-to-graph") throw new Error("Supply one OSM PBF or XML file per run");
    if (inspect && list.some(([path]) => /(^|\/)stops\.txt$/i.test(path))) {
      return bridge.inspectGtfsFiles(list);
    }
    return inspect ? bridge.inspectFiles(list, name, opts) : bridge.importFiles(db, list, name, opts);
  }
  const [name, data] = await upload(input);
  const format = command === "gtfs-to-graph" ? "gtfs"
    : command === "osm-to-graph" ? "osm" : formatOf(name, input.format);
  if (command === "geo-import" && ["gtfs", "osm", "osm.pbf", "pbf"].includes(format)) {
    throw new Error("Use gtfs-to-graph for GTFS and osm-to-graph for OSM PBF or XML");
  }
  const sidecars = input.sidecars ? await listOf(input.sidecars) : undefined;
  return inspect
    ? bridge.inspect(format, data, sidecars, name, opts)
    : bridge.importFile(db, format, data, sidecars, name, opts);
}

async function dispatch(db, command, args, input) {
  const opts = JSON.stringify(args);
  switch (command) {
    case "geo-inspect":
    case "geo-import":
    case "osm-to-graph":
    case "gtfs-to-graph":
      return load(db, command, opts, input);
    case "overture-to-graph":
      return overture(db, args, input);
    case "parcel-to-graph":
      return parcels(db, args, input);
    case "geo-route": {
      if (input == null && args.pairs) throw new Error("Pass the pairs CSV as the third argument");
      let csv;
      if (typeof input === "string") csv = input;
      else if (input != null) {
        const [name, data] = await upload(input);
        args.pairs ||= name;
        csv = new TextDecoder("utf-8", { fatal: true }).decode(data);
      }
      return bridge.route(db, JSON.stringify(args), csv);
    }
    default:
      if (input != null) throw new Error(command + " takes no input file");
      if (command === "geo-describe") return bridge.describe(db, opts);
      if (command === "geo-export") return bridge.exportReport(db, opts);
      if (command === "geo-enrich") return bridge.enrich(db, opts);
      throw new Error("Unimplemented command: " + command);
  }
}

export async function runCommand(db, command, flags, input) {
  return JSON.parse(await dispatch(db, command, flagsFor(command, flags), input));
}
