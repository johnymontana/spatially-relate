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
        "A taxlot and stop share a catchment when the parcel is within the " +
        "900-second walking hull and the stop links to a junction reached " +
        "by 900 seconds from the same origin. The last walk to the stop is " +
        "extra. This result does not measure a parcel-to-stop route.",
      query:
        "MATCH (p:Parcel)-[:IN_WALKSHED]->(i:Isochrone {band:900,profile:'walk',weight:'time',unit:'s'}) " +
        "MATCH (p)-[:WITHIN]->(county:Division {subtype: 'county'}) " +
        "WITH p, i, county ORDER BY p.TLID LIMIT 12 " +
        "MATCH (stop:Stop)-[:WALK]->(:Junction)-[r:REACHABLE]->(k:Isochrone) " +
        "WHERE k.originKey=i.originKey AND k.band<=i.band AND k.profile=i.profile " +
        "AND k.weight=i.weight AND k.unit=i.unit AND r.profile=i.profile AND r.weight=i.weight AND r.unit=i.unit " +
        "RETURN p.TLID AS taxlot, stop.name AS stop, county.name AS county " +
        "ORDER BY taxlot, stop LIMIT 12",
    },
    {
      title: "Rolling it up",
      prose:
        "For each county, count taxlots inside the 900-second hull. Alongside " +
        "that count, show all stops attached to a junction reached by 900 " +
        "seconds from the same origin, regardless of county.",
      query:
        "MATCH (p:Parcel)-[:IN_WALKSHED]->(i:Isochrone {band:900,profile:'walk',weight:'time',unit:'s'}) " +
        "MATCH (p)-[:WITHIN]->(county:Division {subtype: 'county'}) " +
        "WITH county, i, count(DISTINCT p.key) AS parcels " +
        "MATCH (s:Stop)-[:WALK]->(:Junction)-[r:REACHABLE]->(k:Isochrone) " +
        "WHERE k.originKey=i.originKey AND k.band<=i.band AND k.profile=i.profile " +
        "AND k.weight=i.weight AND k.unit=i.unit AND r.profile=i.profile AND r.weight=i.weight AND r.unit=i.unit " +
        "RETURN county.name AS county, i.originKey AS origin, parcels, count(DISTINCT s.key) AS attachedStops",
    },
  ],
};

export default pdxCrossDomainTour;
