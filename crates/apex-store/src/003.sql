ALTER TABLE match_stats ADD COLUMN rank_tier TEXT;
ALTER TABLE match_stats ADD COLUMN rank_points INTEGER;
PRAGMA user_version = 3;
