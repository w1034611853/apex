ALTER TABLE track_points RENAME TO track_points_004;
CREATE TABLE track_points (
    match_id TEXT NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
    timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms >= 0),
    map_x REAL NOT NULL,
    map_y REAL NOT NULL,
    confidence REAL NOT NULL CHECK(confidence BETWEEN 0 AND 1),
    actor TEXT NOT NULL DEFAULT 'self' CHECK(actor IN ('self', 'teammate_1', 'teammate_2')),
    segment_id INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(match_id,actor,timestamp_ms)
);
INSERT INTO track_points
    (match_id,timestamp_ms,map_x,map_y,confidence,actor,segment_id)
SELECT match_id,timestamp_ms,map_x,map_y,confidence,'self',0 FROM track_points_004;
DROP TABLE track_points_004;
ALTER TABLE matches ADD COLUMN teammate_1_name TEXT;
ALTER TABLE matches ADD COLUMN teammate_2_name TEXT;
PRAGMA user_version = 5;
