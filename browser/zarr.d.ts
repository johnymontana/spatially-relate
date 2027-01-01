import type { Band, TileReader } from "./raster.js";

/** Decode one compression step of a stored object. `configuration` is the codec's own metadata. */
export type ZarrDecoder = (bytes: Uint8Array, configuration: Record<string, unknown>) =>
  Uint8Array | Promise<Uint8Array>;
/** Accept the stored bytes of a key, or null where the store has no such object.
 * Return false or throw to reject them. It runs before anything is decoded. */
export type ZarrVerifier = (key: string, bytes: Uint8Array | null) =>
  boolean | void | Promise<boolean | void>;

export interface ZarrOptions {
  /** Path of the array inside the store, such as "tas" or "monthly/tas". Omit it only
   * when the address is the array itself. Its coordinate arrays are then out of reach, so supply
   * `affine`. */
  array?: string;
  /** Zarr format. By default version 3 metadata is tried first, then version 2. */
  version?: 2 | 3;
  /** One name per dimension, for a store that does not record them. */
  dimensions?: readonly string[];
  /** The dimension that runs along columns. Default: lon or longitude. */
  x?: string;
  /** The dimension that runs along rows. Default: lat or latitude. */
  y?: string;
  /** The grid transform. Supply it to skip the coordinate arrays. Required when `array` is omitted. */
  affine?: Band["affine"];
  /** Map a store key such as "tas/c/0/0" to its address, or to null when it is known to be absent. */
  resolve?(key: string): string | URL | null | Promise<string | URL | null>;
  verify?: ZarrVerifier;
  /** Default: the global fetch. Requests omit credentials. */
  fetch?(url: string | URL, init: RequestInit): Promise<Response>;
  /** Decoders by codec name, for compressors other than gzip, zlib, zstd and blosc, or to replace one. */
  codecs?: Readonly<Record<string, ZarrDecoder>>;
  /** Decoded chunks kept in memory, and the largest single chunk. Default: 64 MiB. */
  cacheBytes?: number;
  /** Stored bytes this store may receive in total. Default: no limit. */
  maxTransferBytes?: number;
  /** Cancels opening. Each raster query takes its own signal. */
  signal?: AbortSignal;
}
export interface ZarrSlabOptions {
  /** A zero-based index along every dimension other than x and y. One of length 1 may be left out. */
  select?: Readonly<Record<string, number>>;
  /** Replace what the store's attributes say about the values. An undefined field keeps the store's value. */
  band?: Partial<Omit<Band, "width" | "height" | "affine">>;
}
export interface ZarrArray {
  readonly version: 2 | 3;
  readonly path: string;
  readonly dataType: string;
  readonly dimensions: string[];
  readonly shape: number[];
  readonly chunkShape: number[];
  readonly attributes: Record<string, unknown>;
  /** Running totals since the store was opened. */
  readonly usage: { requests: number; storedBytes: number; missingChunks: number; cachedBytes: number };
  /** One two-dimensional plane, as the two arguments that openRaster takes. Reads no chunk. */
  slab(options?: ZarrSlabOptions): { band: Band; pixels: TileReader };
}
export function openZarr(store: string | URL, options?: ZarrOptions): Promise<ZarrArray>;
export function sha256Verifier(files: Readonly<Record<string, string>> | Iterable<readonly [string, string]>): ZarrVerifier;
