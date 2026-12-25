CREATE TABLE matches (
    id TEXT NOT NULL PRIMARY KEY,
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    map_name TEXT NOT NULL,
    mode TEXT NOT NULL,
    legend TEXT NOT NULL,
    video_path TEXT,
    pack_id TEXT,
    status TEXT NOT NULL
);
CREATE TABLE match_stats (
    match_id TEXT PRIMARY KEY NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
    placement INTEGER,
    kills INTEGER NOT NULL,
    assists INTEGER NOT NULL,
    participations INTEGER NOT NULL,
    damage INTEGER NOT NULL,
    survival_secs INTEGER NOT NULL,
    rp_delta INTEGER
);
CREATE TABLE combat_events (
    match_id TEXT NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms >= 0),
    kind TEXT NOT NULL,
    map_x REAL,
    map_y REAL,
    confidence REAL NOT NULL CHECK(confidence BETWEEN 0 AND 1),
    counted INTEGER NOT NULL,
    PRIMARY KEY(match_id,id),
    CHECK((map_x IS NULL) = (map_y IS NULL))
);
CREATE TABLE track_points (
    match_id TEXT NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
    timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms >= 0),
    map_x REAL NOT NULL,
    map_y REAL NOT NULL,
    confidence REAL NOT NULL CHECK(confidence BETWEEN 0 AND 1),
    PRIMARY KEY(match_id,timestamp_ms)
);
CREATE TABLE ring_zones (
    match_id TEXT NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
    round INTEGER NOT NULL,
    timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms >= 0),
    center_x REAL NOT NULL,
    center_y REAL NOT NULL,
    radius REAL NOT NULL CHECK(radius >= 0),
    kind TEXT NOT NULL,
    confidence REAL NOT NULL CHECK(confidence BETWEEN 0 AND 1)
);
CREATE INDEX matches_by_map ON matches(map_name,started_at);
CREATE INDEX events_by_time ON combat_events(match_id,timestamp_ms);
CREATE INDEX rings_by_time ON ring_zones(match_id,timestamp_ms);
PRAGMA user_version=1;
