MATCH (b:Building)<-[:NEAR]-(s:Section)-[:STAGED_AT]->(j:Junction)
RETURN DISTINCT b.key AS building, j.key AS stage
ORDER BY building
