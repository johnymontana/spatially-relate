MATCH (s:Section), (j:Junction {key:'b'})
WHERE s.key IN ['west', 'east']
MERGE (s)-[:STAGED_AT {key:s.key}]->(j)
