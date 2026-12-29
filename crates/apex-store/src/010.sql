ALTER TABLE matches ADD COLUMN rp_source TEXT NOT NULL DEFAULT 'unknown';
ALTER TABLE matches ADD COLUMN manual_locks TEXT NOT NULL DEFAULT '';
ALTER TABLE matches ADD COLUMN rank_table_version TEXT NOT NULL DEFAULT 'legacy_v1';
UPDATE matches SET rp_source='manual' WHERE edited=1;
CREATE TABLE lobby_rp_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_name TEXT NOT NULL,
    observed_at INTEGER NOT NULL,
    rank_tier TEXT NOT NULL,
    rank_points INTEGER NOT NULL CHECK(rank_points BETWEEN 0 AND 999999)
);
CREATE INDEX lobby_rp_history_account_time
    ON lobby_rp_history(account_name,observed_at,id);
PRAGMA user_version=10;
