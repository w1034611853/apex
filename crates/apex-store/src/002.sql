ALTER TABLE match_stats RENAME TO old_stats;
CREATE TABLE match_stats (
    match_id TEXT PRIMARY KEY NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
    placement INTEGER,
    kills INTEGER,
    assists INTEGER,
    participations INTEGER,
    damage INTEGER,
    survival_secs INTEGER,
    rp_delta INTEGER
);
INSERT INTO match_stats SELECT * FROM old_stats;
DROP TABLE old_stats;
PRAGMA user_version = 2;
