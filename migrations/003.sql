BEGIN;
CREATE TABLE device_logins(
 digest TEXT PRIMARY KEY,
 device TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
 sub TEXT NOT NULL REFERENCES users(sub) ON DELETE CASCADE,
 expires INTEGER NOT NULL
);
CREATE INDEX device_logins_device ON device_logins(device);
PRAGMA user_version=3;
COMMIT;
