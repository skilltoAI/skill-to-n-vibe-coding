BEGIN;
CREATE TABLE paired_access(
 device TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
 recipient TEXT NOT NULL REFERENCES users(sub) ON DELETE CASCADE,
 credential TEXT NOT NULL, created INTEGER NOT NULL DEFAULT(unixepoch()),
 PRIMARY KEY(device,recipient,credential)
);
CREATE INDEX paired_recipient ON paired_access(recipient,device);
ALTER TABLE devices ADD COLUMN pair_version INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN inline_spec TEXT;
PRAGMA user_version=7;
COMMIT;
