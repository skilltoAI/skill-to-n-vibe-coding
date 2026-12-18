BEGIN;
ALTER TABLE devices ADD COLUMN platform TEXT NOT NULL DEFAULT 'unknown'
  CHECK(platform IN ('windows','macos','unknown'));
CREATE TABLE account_share_codes(
  sub TEXT PRIMARY KEY REFERENCES users(sub) ON DELETE CASCADE,
  code TEXT NOT NULL UNIQUE
);
CREATE TABLE device_shares(
  grant_id INTEGER PRIMARY KEY AUTOINCREMENT,
  device TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
  recipient TEXT NOT NULL REFERENCES users(sub) ON DELETE CASCADE,
  created INTEGER NOT NULL DEFAULT(unixepoch()),
  UNIQUE(device,recipient)
);
CREATE INDEX shares_recipient ON device_shares(recipient);
PRAGMA user_version=4;
COMMIT;
