ALTER TABLE matches ADD COLUMN account_name TEXT NOT NULL DEFAULT '';
CREATE INDEX IF NOT EXISTS idx_matches_account_name ON matches(account_name);
PRAGMA user_version = 4;
