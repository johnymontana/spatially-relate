MATCH (g:Junction {key:'ground'}), (b:Junction {key:'bridge'}),
      (a:Junction {key:'lobby'}), (u:Junction {key:'upper'})
MERGE (g)-[:SEGMENT {key:'ramp', lengthM:30.0, foot:true}]->(b)
MERGE (a)-[:SEGMENT {key:'stairs', lengthM:6.0, foot:true}]->(u)
