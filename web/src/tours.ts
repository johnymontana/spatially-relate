/** Tour definitions: the app's guided narratives.
 *
 * A tour is committed data, not code: an ordered list of steps. Each has
 * prose and one prebuilt Cypher query, and may direct the view: where the
 * camera goes, which layers show and how they are styled, a second query
 * to draw, and a tool to run (the morph, the service day, the space-time
 * cube, a live walk-shed). `test/tours.validate.mjs` checks all of it. One file per tour under
 * `src/tours/<id>.ts`, default-exporting a `Tour`, registered by an import
 * below. */

import { parcelCityEnabled } from "./registry";
import { parcelCityTour } from "./tours/parcel-city";
import { fixturesTour } from "./tours/fixtures";
import { pdxWalkshedTour } from "./tours/pdx-walkshed";
import { pdxTransitTour } from "./tours/pdx-transit";
import { h3FusionTour } from "./tours/h3-fusion";
import { pdxContainmentTour } from "./tours/pdx-containment";
import { pdxParcelsTour } from "./tours/pdx-parcels";
import { pdxCrossDomainTour } from "./tours/pdx-cross-domain";
import { warehouseTour } from "./tours/warehouse";
import { bordersTour } from "./tours/borders";
import { districtsTour } from "./tours/districts";
import { conflationTour } from "./tours/conflation";
import { oneWayOutTour } from "./tours/one-way-out";
import { traceTour } from "./tours/trace";
import { lineageTour } from "./tours/lineage";

/** Where the camera goes for a step. */
export interface StepView {
  center: [number, number];
  zoom: number;
  pitch?: number;
  bearing?: number;
}

export interface TourStep {
  /** Compare the reference run with the loaded Portland layers. */
  walkshed?: "junctions" | "buildings";
  /** Short step heading in the steps list. */
  title: string;
  /** The narrative: a paragraph of prose shown when the step is active. */
  prose: string;
  /** The prebuilt Cypher query, run against the tour's store: its rows
   * fill the console table. */
  query: string;
  /** A second query whose geometry-bearing rows go on the map (the
   * step's own query often returns counts, which draw nothing). */
  highlight?: string;
  /** The camera for this step; without it the map fits what was drawn. */
  view?: StepView;
  /** Draw the map on a globe for this step (true), or flat (false);
   * absent leaves it as the reader has it. */
  globe?: boolean;
  /** Layers to switch on (`n:<Label>`, `r:<TYPE>`), loading them first. */
  show?: string[];
  /** Layers to switch off. */
  hide?: string[];
  /** How to style a layer for this step: colour by one property, stand
   * polygons up by another. An omitted key leaves that style as it is; an
   * empty string clears it. */
  style?: Record<string, { colorBy?: string; heightBy?: string }>;
  /** A tool to run on the map for this step; leaving the step closes it. */
  tool?:
    | { kind: "morph" }
    | { kind: "day" | "cube"; at: number }
    /** Show only the layers one of the store's own run records names:
     * the first run whose record names `names` (a label or a type). */
    | { kind: "run"; names: string }
    | {
        /** Two labels on one H3 lattice: each cell as tall as it holds
         * of `height`, coloured by how many it holds of `color`. */
        kind: "hexagons";
        height: string;
        color: string;
        res: 8 | 9 | 10 | 11;
      }
    | {
        /** Reach by transit from a stop (its key) leaving at `at` seconds
         * into the service day, within `budget` minutes; `to` adds the
         * journey to another stop, `cube` draws both through the
         * space-time cube. */
        kind: "transit";
        from: string;
        at: number;
        budget?: 15 | 30 | 45 | 60;
        to?: string;
        cube?: boolean;
      }
    | {
        /** A route between two points on the store's network; `close`
         * first takes the street nearest that point out of the network in
         * memory (a what-if: nothing is written). */
        kind: "route";
        from: [number, number];
        to: [number, number];
        close?: [number, number];
      }
    | {
        kind: "reach";
        at: [number, number];
        bands: string;
        weight: "time" | "distance";
        profile?: "walk" | "bike" | "drive";
      };
}

export interface Tour {
  id: string;
  /** Registry id of the store the tour runs against (`registry.ts`). */
  store: string;
  title: string;
  summary: string;
  /** The local frame the tour's positions are given in, when its store
   * is in one: a step's `view.center` and a tool's `at` are then `[x, y]`
   * in that frame's metres, not a longitude and latitude. */
  frame?: string;
  /** The step photographed for the story's card (`npm run gallery`);
   * the first when absent. */
  cover?: number;
  steps: TourStep[];
}

export const TOURS: Tour[] = [
  pdxWalkshedTour,
  pdxTransitTour,
  h3FusionTour,
  pdxContainmentTour,
  pdxParcelsTour,
  pdxCrossDomainTour,
  bordersTour,
  districtsTour,
  conflationTour,
  oneWayOutTour,
  traceTour,
  warehouseTour,
  fixturesTour,
  lineageTour,
  ...(parcelCityEnabled ? [parcelCityTour] : []),
];

export function toursFor(store: string): Tour[] {
  return TOURS.filter((t) => t.store === store);
}

export function tourById(id: string): Tour | undefined {
  return TOURS.find((t) => t.id === id);
}
