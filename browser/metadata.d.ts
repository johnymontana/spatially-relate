import type { RelateDb } from "@relate/relate-wasm";

export function readOntology(db: RelateDb): Record<string, unknown> | null;
export function syncOntology(db: RelateDb, profile?: string, refresh?: boolean): Record<string, unknown>;
