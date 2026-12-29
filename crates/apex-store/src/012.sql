ALTER TABLE matches ADD COLUMN video_start_ms INTEGER NOT NULL DEFAULT 0;
CREATE INDEX IF NOT EXISTS matches_video_path_ci ON matches(video_path COLLATE NOCASE);
PRAGMA user_version=12;
