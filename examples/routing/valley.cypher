CREATE (:Frame {key:'valley', unit:'m'}),
  (w:Junction {key:'west', frame:'valley', loc:point({x:0.0, y:0.0})}),
  (j:Junction {key:'joint', frame:'valley', loc:point({x:20.0, y:0.0})}),
  (e:Junction {key:'east', frame:'valley', loc:point({x:60.0, y:0.0})}),
  (w)-[:SEGMENT {key:'west/0/f', lengthM:20.0, car:true}]->(j),
  (j)-[:SEGMENT {key:'deck/0/f', lengthM:40.0, car:true}]->(e)
