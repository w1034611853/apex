ALTER TABLE matches ADD COLUMN needs_review INTEGER NOT NULL DEFAULT 0;
ALTER TABLE matches ADD COLUMN review_note TEXT;
ALTER TABLE matches ADD COLUMN review_snapshot_path TEXT;
ALTER TABLE match_stats ADD COLUMN knocks INTEGER;
PRAGMA user_version = 6;
