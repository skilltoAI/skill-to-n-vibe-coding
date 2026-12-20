BEGIN;
-- Separate consent from legacy account-wide pairing. No permission backfill.
CREATE TABLE vibe_pairs(
 host TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
 src TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
 recipient TEXT NOT NULL REFERENCES users(sub) ON DELETE CASCADE,
 credential TEXT NOT NULL,created INTEGER NOT NULL DEFAULT(unixepoch()),
 PRIMARY KEY(host,src), UNIQUE(host,credential));
CREATE TABLE vibe_ceiling(scope TEXT NOT NULL, subject TEXT NOT NULL, mask INTEGER NOT NULL,
 PRIMARY KEY(scope,subject));
PRAGMA user_version=8;
COMMIT;
