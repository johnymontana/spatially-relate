import queries from "../../../crates/relate-geo-child/src/statements/parcels/city.json";
import type { StepView, Tour } from "../tours";

const view: StepView = { center: [-87.495, 43.2025], zoom: 15.75 };

export const parcelCityTour: Tour = {
  id: "parcel-city",
  store: "parcel-city",
  title: "Which lots touch the condominium?",
  summary: "Count the lots in a synthetic city and trace the neighbours of a condominium.",
  steps: [
    {
      title: "Count the outlines",
      prose:
        "This invented city straddles two counties. It has 34 parcels but only 32 footprints. " +
        "Look for the building with several units on one piece of land.",
      view,
      query: queries.totals,
      show: ["n:Parcel"],
      hide: ["r:TOUCHES"],
    },
    {
      title: "Find the three units",
      prose:
        "These three parcel records share the highlighted outline. Each keeps its own key. " +
        "One unit represents the stack when we look for neighbours.",
      view,
      query: queries.units,
      highlight: queries.highlight,
      show: ["n:Parcel"],
      hide: ["r:TOUCHES"],
    },
    {
      title: "Measure a shared edge",
      prose:
        "Eight lots touch the condominium. Four meet it only at a corner. " +
        "The table and highlights pick out the other four, with their shared edges measured in metres.",
      view,
      query: queries.neighbours,
      highlight: queries.edges,
      show: ["n:Parcel", "r:TOUCHES"],
    },
  ],
};
