BEGIN IMMEDIATE;
ALTER TABLE periods ADD COLUMN upgrade_id TEXT;
ALTER TABLE orders ADD COLUMN paid_at INTEGER;
ALTER TABLE orders ADD COLUMN checked_at INTEGER NOT NULL DEFAULT 0;
CREATE INDEX orders_check ON orders(state,checked_at);
PRAGMA user_version=6;
COMMIT;
