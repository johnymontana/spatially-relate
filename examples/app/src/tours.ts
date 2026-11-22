/** Tour definitions: the showcase's guided narratives (design D7).
 *
 * A tour is committed data, not code: an ordered list of steps, each a block
 * of prose and one prebuilt Cypher query the app runs against the tour's
 * store when the step is selected (results render in the console table and,
 * when they carry geometry, on the map). One file per tour under
 * `src/tours/<id>.ts`, default-exporting a `Tour`, registered by an import
 * below. */

import { fixturesTour } from "./tours/fixtures";
import { pdxWalkshedTour } from "./tours/pdx-walkshed";
import { pdxTransitTour } from "./tours/pdx-transit";
import { h3FusionTour } from "./tours/h3-fusion";
import { pdxContainmentTour } from "./tours/pdx-containment";
import { pdxParcelsTour } from "./tours/pdx-parcels";
import { pdxCrossDomainTour } from "./tours/pdx-cross-domain";

export interface TourStep {
  /** Short step heading in the steps list. */
  title: string;
  /** The narrative: a paragraph of prose shown when the step is active. */
  prose: string;
  /** The prebuilt Cypher query, run against the tour's store. */
  query: string;
}

export interface Tour {
  id: string;
  /** Registry id of the store the tour runs against (`registry.ts`). */
  store: string;
  title: string;
  summary: string;
  steps: TourStep[];
}

export const TOURS: Tour[] = [
  pdxWalkshedTour,
  pdxTransitTour,
  h3FusionTour,
  pdxContainmentTour,
  pdxParcelsTour,
  pdxCrossDomainTour,
  fixturesTour,
];

export function toursFor(store: string): Tour[] {
  return TOURS.filter((t) => t.store === store);
}

export function tourById(id: string): Tour | undefined {
  return TOURS.find((t) => t.id === id);
}
