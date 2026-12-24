import type { RelateDb } from "@relate/relate-wasm";

export type OntologyProfile =
  | "all" | "workspace"
  | "geo-inspect" | "geo-import" | "geo-enrich" | "geo-route"
  | "geo-describe" | "geo-export" | "overture-to-graph" | "osm-to-graph" | "gtfs-to-graph"
  | "fixtures" | "pdx" | "pdx-raw" | "h3-fusion" | "borders" | "districts"
  | "conflation" | "one-way-out" | "trace" | "warehouse";

export interface OntologyProperty {
  type: string;
  description: string;
  key?: boolean;
  one_of?: string[];
}

export interface OntologyNode {
  label: string;
  labels?: { implied: string[] };
  description: string;
  properties: Record<string, OntologyProperty>;
}

export interface OntologyRelationship {
  type: string;
  from: { node: string };
  to: { node: string };
  description: string;
  properties: Record<string, OntologyProperty>;
}

/** Input document for db.ontology.set. Relate canonicalizes label and
 * key shorthand when writing it to the store. */
export interface SpatialOntology {
  schema: string;
  id: string;
  version: string;
  name: string;
  description: string;
  nodes: Record<string, OntologyNode>;
  relationships: Record<string, OntologyRelationship>;
  extensions: {
    custom: {
      managedBy: "spatially-relate";
      profile: OntologyProfile;
      convention: string;
      discovery: "template" | "exact" | "sample";
      sampleSize?: number;
    };
  };
}

export const ontologyProfiles: readonly OntologyProfile[];
export function isSpatialOntology(document: unknown): boolean;
/** Full vocabulary, command or curated store, including unloaded pack parts. */
export function spatialOntology(profile?: OntologyProfile): SpatialOntology;
/** Read the current store. Above 10,000 entities, sample 16 rows per label
 * and relationship type unless exact requests a full scan. This never
 * installs the document. */
export function storeOntology(
  db: Pick<RelateDb, "execute">,
  profile?: OntologyProfile,
  options?: { exact?: boolean },
): SpatialOntology;
