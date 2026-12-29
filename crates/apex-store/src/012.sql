ALTER TABLE matches ADD COLUMN video_start_ms INTEGER DEFAULT 0;
CREATE INDEX IF NOT EXISTS matches_video_path_ci ON matches(video_path COLLATE NOCASE);

-- Legacy simulator IDs were epoch microseconds + segment index.
-- Keep an unknown offset unless the entire consecutive batch is consistent.
UPDATE matches SET video_start_ms=NULL WHERE capture='import';
WITH numbered AS (
    SELECT id,video_path,started_at,ended_at,CAST(id AS INTEGER) AS n,
           CAST(id AS INTEGER)-ROW_NUMBER() OVER (PARTITION BY video_path ORDER BY CAST(id AS INTEGER)) AS batch
    FROM matches WHERE capture='import' AND LENGTH(video_path)>0
        AND CAST(CAST(id AS INTEGER) AS TEXT)=id AND CAST(id AS INTEGER)>0
), segments AS (
    SELECT *,MIN(n) OVER w / 1000 AS epoch,
           LAG(ended_at) OVER (PARTITION BY video_path,batch ORDER BY n) AS previous_end
    FROM numbered WINDOW w AS (PARTITION BY video_path,batch)
), valid AS (
    SELECT video_path,batch FROM segments s GROUP BY video_path,batch
    HAVING COUNT(*)>=2 AND MIN(CASE WHEN started_at>=epoch AND ended_at>started_at
        AND (previous_end IS NULL OR previous_end<=started_at)
        AND NOT EXISTS (SELECT 1 FROM combat_events e WHERE e.match_id=s.id
            AND (e.timestamp_ms<started_at-epoch OR e.timestamp_ms>=ended_at-epoch))
        THEN 1 ELSE 0 END)=1
)
UPDATE matches SET video_start_ms=s.started_at-s.epoch
FROM segments s JOIN valid USING(video_path,batch) WHERE matches.id=s.id;

PRAGMA user_version=12;
