CREATE TABLE match_squad_members (
    match_id TEXT NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
    slot INTEGER NOT NULL,
    player_name TEXT NOT NULL,
    legend TEXT,
    is_local INTEGER NOT NULL,
    kills INTEGER,
    assists INTEGER,
    knocks INTEGER,
    damage INTEGER,
    survival_time_s INTEGER,
    PRIMARY KEY(match_id, slot)
);

UPDATE matches SET mode=CASE
    WHEN INSTR(LOWER(mode),'ranked')>0 OR INSTR(mode,'排位赛')>0 OR INSTR(mode,'排位賽')>0 THEN 'ranked'
    WHEN INSTR(LOWER(mode),'trios')>0 OR INSTR(LOWER(mode),'duos')>0
        OR INSTR(mode,'三人组')>0 OR INSTR(mode,'三人組')>0
        OR INSTR(mode,'双人组')>0 OR INSTR(mode,'雙人組')>0 THEN 'pubs'
    WHEN INSTR(LOWER(mode),'tdm')>0 OR INSTR(LOWER(mode),'control')>0
        OR INSTR(LOWER(mode),'gun run')>0 OR INSTR(LOWER(mode),'mixtape')>0
        OR INSTR(mode,'团队死斗')>0 OR INSTR(mode,'團隊死鬥')>0
        OR INSTR(mode,'控制')>0 OR INSTR(mode,'子弹时间')>0
        OR INSTR(mode,'子彈時間')>0 OR INSTR(mode,'混战')>0 OR INSTR(mode,'混戰')>0 THEN 'mixtape'
    WHEN INSTR(LOWER(mode),'wildcard')>0 OR INSTR(LOWER(mode),'ltm')>0
        OR INSTR(mode,'外卡')>0 OR INSTR(mode,'限时')>0 OR INSTR(mode,'限時')>0 THEN 'ltm'
    ELSE 'unknown'
END
WHERE mode NOT IN ('ranked','pubs','mixtape','ltm','unknown');

UPDATE matches SET mode='ranked'
WHERE (mode NOT IN ('pubs','mixtape','ltm') OR rp_source='verified_ranked_page') AND EXISTS (
    SELECT 1 FROM match_stats s WHERE s.match_id=matches.id
    AND (s.rank_points IS NOT NULL OR LENGTH(TRIM(COALESCE(s.rank_tier,'')))>0
        OR s.rp_delta!=0 OR (s.rp_delta IS NOT NULL AND mode NOT IN ('pubs','mixtape','ltm')))
);

UPDATE matches SET needs_review=0,review_note=NULL
WHERE mode IN ('pubs','mixtape','ltm') AND review_note='排位分待核对';

UPDATE matches SET needs_review=1,review_note=COALESCE(review_note,'模式与排位证据冲突')
WHERE mode IN ('pubs','mixtape','ltm') AND EXISTS (SELECT 1 FROM match_stats WHERE match_id=matches.id AND (rank_points IS NOT NULL OR rank_tier IS NOT NULL OR rp_delta!=0));
UPDATE match_stats SET rp_delta=NULL WHERE rp_delta=0 AND match_id IN (SELECT id FROM matches WHERE mode IN ('pubs','mixtape','ltm') AND needs_review=0);

DELETE FROM hwapex_rank_outbox
WHERE status!='synced' AND local_match_id IN
    (SELECT id FROM matches WHERE mode IN ('pubs','mixtape','ltm'));

PRAGMA user_version=11;
