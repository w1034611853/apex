ALTER TABLE ring_zones ADD COLUMN source TEXT NOT NULL DEFAULT 'legacy';
ALTER TABLE ring_zones ADD COLUMN closing_started_at_ms INTEGER;
ALTER TABLE ring_zones ADD COLUMN closed_at_ms INTEGER;
PRAGMA user_version=9;
