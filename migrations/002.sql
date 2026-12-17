-- Newly enrolled devices may check approval status. Explicit denials block sign-in entirely.
CREATE TABLE IF NOT EXISTS login_denials(
 scope TEXT NOT NULL CHECK(scope IN ('user','device')),
 subject TEXT NOT NULL,
 PRIMARY KEY(scope,subject));
CREATE TABLE IF NOT EXISTS business_types(
 business TEXT PRIMARY KEY, kind TEXT NOT NULL, target TEXT NOT NULL);
PRAGMA user_version=2;
