/** The cross-domain tour on the pdx store (design D15): parcels, walk-sheds,
 * transit stops and the admin hierarchy are co-located, so a parcel × its
 * walk-shed × the stops inside it × its county is one Cypher query. */

import type { Tour } from "../tours";

export const pdxCrossDomainTour: Tour = {
  id: "pdx-cross-domain",
  store: "pdx",
  title: "Four layers, one query",
  summary:
    "Cadastral parcels, a routed walk-shed, the transit feed and the " +
    "administrative hierarchy came from four different sources — but they " +
    "share one store, so a question that crosses them needs no federation, " +
    "no joins-by-key and no map-matching at query time.",
  steps: [
    {
      title: "The four layers",
      prose:
        "One store holds all of it: parcels from the county shapefile, " +
        "isochrones from geo-route, stops from TriMet GTFS, divisions from " +
        "Overture. Cypher cannot join across connections — co-location is " +
        "the point.",
      query:
        "MATCH (n) WHERE n:Parcel OR n:Isochrone OR n:Stop OR n:Division " +
        "RETURN labels(n)[0] AS layer, count(*) AS nodes ORDER BY nodes DESC",
      view: { center: [-122.6794, 45.5189], zoom: 14 },
      show: ["n:Isochrone", "n:Stop"],
      hide: ["n:Building", "n:Place"],
    },
    {
      title: "Parcel × walk-shed × stop × county",
      prose:
        "The showcase query: a taxlot, the fifteen-minute walk-shed from " +
        "Pioneer Square it sits in, the transit stops reachable from inside " +
        "that band (via WALK to the street network, then REACHABLE), and " +
        "the county the parcel sits in. Four datasets, four traversals, one " +
        "pattern.",
      query:
        "MATCH (p:Parcel)-[:IN_WALKSHED]->(i:Isochrone {band: 900}) " +
        "MATCH (p)-[:WITHIN]->(county:Division {subtype: 'county'}) " +
        "MATCH (stop:Stop)-[:WALK]->(:Junction)-[:REACHABLE]->(i) " +
        "RETURN p.TLID AS taxlot, stop.name AS stop, county.name AS county " +
        "ORDER BY taxlot, stop LIMIT 12",
    },
    {
      title: "Rolling it up",
      prose:
        "The same layers aggregate together too: how many parcels and how " +
        "many stops fall in the walk-shed, in the county it lives in.",
      query:
        "MATCH (p:Parcel)-[:IN_WALKSHED]->(:Isochrone {band: 900}) " +
        "MATCH (p)-[:WITHIN]->(county:Division {subtype: 'county'}) " +
        "WITH county, count(p) AS parcels " +
        "MATCH (s:Stop)-[:WALK]->(:Junction)-[:REACHABLE]->" +
        "(:Isochrone {band: 900}) " +
        "RETURN county.name AS county, parcels, count(DISTINCT s) AS stops",
    },
  ],
};

export default pdxCrossDomainTour;
