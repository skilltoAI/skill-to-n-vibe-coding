BEGIN IMMEDIATE;
ALTER TABLE vibe_pairs RENAME TO prior_vibe;
CREATE TABLE vibe_pairs(
 host TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
 src TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
 recipient TEXT NOT NULL REFERENCES users(sub) ON DELETE CASCADE,
 credential TEXT NOT NULL, created INTEGER NOT NULL DEFAULT(unixepoch()),
 vibe INTEGER NOT NULL DEFAULT 1, standard INTEGER NOT NULL DEFAULT 0,
 revision TEXT NOT NULL DEFAULT(lower(hex(randomblob(16)))), PRIMARY KEY(host,src));
-- A legacy proof is attributable only if its timestamp matches exactly one
-- paired audit for that account and one surviving credential.
CREATE TEMP TABLE candidates AS
SELECT host,src,recipient,credential,created,1 AS vibe FROM prior_vibe
UNION ALL SELECT p.device,a.actor,p.recipient,p.credential,p.created,0
 FROM paired_access p JOIN audit a ON a.event='paired' AND a.object=p.device AND a.ts=p.created
 JOIN devices d ON d.id=a.actor AND d.sub=p.recipient;
INSERT INTO vibe_pairs(host,src,recipient,credential,created,vibe,standard)
 SELECT host,src,recipient,credential,created,vibe,1-vibe FROM candidates x
 WHERE (SELECT count(*) FROM candidates c WHERE c.host=x.host AND c.src=x.src AND c.created>=x.created)=1
 AND (SELECT count(*) FROM candidates c WHERE c.host=x.host AND c.credential=x.credential AND c.created=x.created)=1
 AND EXISTS(SELECT 1 FROM devices WHERE id=x.src AND sub=x.recipient)
 AND (vibe=1 OR (SELECT count(*) FROM audit WHERE event='paired' AND actor=x.src AND object=x.host AND ts=x.created)=1)
 AND NOT EXISTS(SELECT 1 FROM audit WHERE actor=x.src AND object=x.host AND event='paired' AND ts>x.created)
 AND NOT EXISTS(SELECT 1 FROM paired_access p WHERE p.device=x.host AND p.recipient=x.recipient AND p.created>=x.created AND NOT EXISTS(SELECT 1 FROM candidates c WHERE c.host=p.device AND c.credential=p.credential AND c.recipient=p.recipient));
DROP TABLE candidates;
DROP TABLE prior_vibe;
DELETE FROM paired_access;
CREATE TABLE IF NOT EXISTS owner_links(host TEXT REFERENCES devices(id) ON DELETE CASCADE,src TEXT REFERENCES devices(id) ON DELETE CASCADE, sub TEXT NOT NULL, credential TEXT UNIQUE, PRIMARY KEY(host,src));
PRAGMA user_version=9;
COMMIT;
