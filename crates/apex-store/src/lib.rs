//! Match times are Unix milliseconds. Telemetry uses milliseconds from match start.
//! Coordinates use the selected map pack's coordinate system.
use rusqlite::{Connection, OptionalExtension, Result, params};
use serde::{Deserialize, Serialize};
use std::path::Path;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Match {
    pub id: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub map_name: String,
    pub mode: String,
    pub legend: String,
    pub video_path: Option<String>,
    pub pack_id: Option<String>,
    pub status: String,
}
const MATCH_SELECT: &str = "SELECT id, started_at, ended_at, map_name, mode, legend, video_path, pack_id, status FROM matches";
fn decode_match(row: &rusqlite::Row) -> Result<Match> {
    Ok(Match {
        id: row.get(0)?,
        started_at: row.get(1)?,
        ended_at: row.get(2)?,
        map_name: row.get(3)?,
        mode: row.get(4)?,
        legend: row.get(5)?,
        video_path: row.get(6)?,
        pack_id: row.get(7)?,
        status: row.get(8)?,
    })
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Stats {
    pub placement: Option<i64>,
    pub kills: Option<i64>,
    pub assists: Option<i64>,
    pub participations: Option<i64>,
    pub damage: Option<i64>,
    pub survival_secs: Option<i64>,
    pub rp_delta: Option<i64>,
    pub rank_tier: Option<String>,
    pub rank_points: Option<i64>,
}
impl Stats {
    fn sanitized(mut self) -> Self {
        let plausible = |value: Option<i64>, max: i64| value.filter(|v| (0..=max).contains(v));
        self.kills = plausible(self.kills, 60);
        self.assists = plausible(self.assists, 60);
        self.participations = plausible(self.participations, 60);
        self.damage = plausible(self.damage, 30000);
        self
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CombatEvent {
    pub id: String,
    pub timestamp_ms: i64,
    pub kind: String,
    pub map_x: Option<f64>,
    pub map_y: Option<f64>,
    pub confidence: f64,
    pub counted: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TrackPoint {
    pub timestamp_ms: i64,
    pub map_x: f64,
    pub map_y: f64,
    pub confidence: f64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RingZone {
    pub round: i64,
    pub timestamp_ms: i64,
    pub center_x: f64,
    pub center_y: f64,
    pub radius: f64,
    pub kind: String,
    pub confidence: f64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]

pub struct Review {
    pub game: Match,
    pub stats: Option<Stats>,
    pub combat_events: Vec<CombatEvent>,
    pub track_points: Vec<TrackPoint>,
    pub ring_zones: Vec<RingZone>,
}
#[derive(Default, Clone, Copy)]
pub struct Filter<'a> {
    pub map_name: Option<&'a str>,
    pub legend: Option<&'a str>,
    pub mode: Option<&'a str>,
}
#[derive(Debug, Serialize, PartialEq)]
pub struct HeatPoint {
    pub kind: String,
    pub map_x: f64,
    pub map_y: f64,
    pub count: i64,
}
pub struct Store(Connection);
impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut db = Connection::open(path)?;
        db.pragma_update(None, "foreign_keys", true)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version = tx.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?;
        match version {
            0 => {
                tx.execute_batch(include_str!("001.sql"))?;
                tx.execute_batch(include_str!("002.sql"))?
            }
            1 => tx.execute_batch(include_str!("002.sql"))?,
            2 | 3 => (),
            v => {
                return Err(rusqlite::Error::InvalidParameterName(format!(
                    "unsupported schema version {v}"
                )));
            }
        }
        if version < 3 {
            tx.execute_batch(include_str!("003.sql"))?;
        }
        tx.commit()?;
        Ok(Self(db))
    }
    /// Insert or replace a complete snapshot. Omitted telemetry is removed.
    pub fn save(&mut self, bundle: &Review) -> Result<()> {
        let tx = self.0.transaction()?;
        let m = &bundle.game;
        tx.execute("DELETE FROM matches WHERE id=?", [&m.id])?;
        tx.execute(
            "INSERT INTO matches
                (id, started_at, ended_at, map_name, mode, legend, video_path, pack_id, status)
                VALUES (?,?,?,?,?,?,?,?,?)",
            params![
                m.id,
                m.started_at,
                m.ended_at,
                m.map_name,
                m.mode,
                m.legend,
                m.video_path,
                m.pack_id,
                m.status
            ],
        )?;
        {
            let mut stmt=tx.prepare("INSERT INTO match_stats
                (match_id, placement, kills, assists, participations, damage, survival_secs, rp_delta, rank_tier, rank_points)
                VALUES (?,?,?,?,?,?,?,?,?,?)")?;
            for v in bundle.stats.iter().cloned().map(Stats::sanitized) {
                stmt.execute(params![
                    m.id,
                    v.placement,
                    v.kills,
                    v.assists,
                    v.participations,
                    v.damage,
                    v.survival_secs,
                    v.rp_delta,
                    v.rank_tier,
                    v.rank_points
                ])?;
            }
        }
        {
            let mut stmt = tx.prepare(
                "INSERT INTO combat_events
                (match_id, id, timestamp_ms, kind, map_x, map_y, confidence, counted)
                VALUES (?,?,?,?,?,?,?,?)",
            )?;
            for v in bundle.combat_events.iter() {
                stmt.execute(params![
                    m.id,
                    v.id,
                    v.timestamp_ms,
                    v.kind,
                    v.map_x,
                    v.map_y,
                    v.confidence,
                    v.counted
                ])?;
            }
        }
        {
            let mut stmt = tx.prepare(
                "INSERT INTO track_points
                (match_id, timestamp_ms, map_x, map_y, confidence)
                VALUES (?,?,?,?,?)",
            )?;
            for v in bundle.track_points.iter() {
                stmt.execute(params![
                    m.id,
                    v.timestamp_ms,
                    v.map_x,
                    v.map_y,
                    v.confidence
                ])?;
            }
        }
        {
            let mut stmt = tx.prepare(
                "INSERT INTO ring_zones
                (match_id, round, timestamp_ms, center_x, center_y, radius, kind, confidence)
                VALUES (?,?,?,?,?,?,?,?)",
            )?;
            for v in bundle.ring_zones.iter() {
                stmt.execute(params![
                    m.id,
                    v.round,
                    v.timestamp_ms,
                    v.center_x,
                    v.center_y,
                    v.radius,
                    v.kind,
                    v.confidence
                ])?;
            }
        }

        tx.commit()
    }

    pub fn update_match_ranked_stats(
        &mut self,
        id: &str,
        rank_tier: Option<&str>,
        rank_points: Option<i64>,
        rp_delta: Option<i64>,
    ) -> Result<bool> {
        let tx = self.0.transaction()?;
        let changed = tx.execute(
            "UPDATE match_stats SET
                rank_tier=COALESCE(?2,rank_tier),
                rank_points=COALESCE(?3,rank_points),
                rp_delta=COALESCE(?4,rp_delta)
             WHERE match_id=?1 AND ((?2 IS NOT NULL AND rank_tier IS NOT ?2)
                OR (?3 IS NOT NULL AND rank_points IS NOT ?3)
                OR (?4 IS NOT NULL AND rp_delta IS NOT ?4))",
            params![id, rank_tier, rank_points, rp_delta],
        )? > 0;
        if changed {
            tx.execute("UPDATE matches SET mode='Ranked' WHERE id=?1", [id])?;
        }
        tx.commit()?;
        Ok(changed)
    }

    pub fn delete(&self, id: &str) -> Result<bool> {
        Ok(self.0.execute("DELETE FROM matches WHERE id=?", [id])? > 0)
    }

    pub fn list(&self, filter: Filter) -> Result<Vec<Match>> {
        self.0
            .prepare(&format!(
                "{MATCH_SELECT} WHERE (?1 IS NULL OR map_name=?1)
                 AND (?2 IS NULL OR legend=?2) AND (?3 IS NULL OR mode=?3) ORDER BY started_at DESC,id"
            ))?
            .query_map(
                params![filter.map_name, filter.legend, filter.mode],
                decode_match,
            )?
            .collect()
    }

    pub fn stats(&self, id: &str) -> Result<Option<Stats>> {
        read_stats(&self.0, id)
    }

    pub fn review(&mut self, id: &str) -> Result<Option<Review>> {
        let tx = self.0.transaction()?;
        let Some(game) = tx
            .query_row(&format!("{MATCH_SELECT} WHERE id=?"), [id], decode_match)
            .optional()?
        else {
            return Ok(None);
        };
        let stats = read_stats(&tx, id)?;
        let combat_events = tx
            .prepare(
                "SELECT id, timestamp_ms, kind, map_x, map_y, confidence, counted
             FROM combat_events
             WHERE match_id=? ORDER BY timestamp_ms, rowid",
            )?
            .query_map([id], |row| {
                Ok(CombatEvent {
                    id: row.get(0)?,
                    timestamp_ms: row.get(1)?,
                    kind: row.get(2)?,
                    map_x: row.get(3)?,
                    map_y: row.get(4)?,
                    confidence: row.get(5)?,
                    counted: row.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        let track_points = tx
            .prepare(
                "SELECT timestamp_ms, map_x, map_y, confidence FROM track_points
             WHERE match_id=? ORDER BY timestamp_ms, rowid",
            )?
            .query_map([id], |row| {
                Ok(TrackPoint {
                    timestamp_ms: row.get(0)?,
                    map_x: row.get(1)?,
                    map_y: row.get(2)?,
                    confidence: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        let ring_zones = tx
            .prepare(
                "SELECT round, timestamp_ms, center_x, center_y, radius, kind, confidence
             FROM ring_zones
             WHERE match_id=? ORDER BY timestamp_ms, rowid",
            )?
            .query_map([id], |row| {
                Ok(RingZone {
                    round: row.get(0)?,
                    timestamp_ms: row.get(1)?,
                    center_x: row.get(2)?,
                    center_y: row.get(3)?,
                    radius: row.get(4)?,
                    kind: row.get(5)?,
                    confidence: row.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>>>()?;

        tx.commit()?;
        Ok(Some(Review {
            game,
            stats,
            combat_events,
            track_points,
            ring_zones,
        }))
    }
    /// Exact coordinate counts per event kind, excluding unlocated and uncounted detections.
    /// Use combat, death and drop as canonical event kinds.
    pub fn heatmap(&self, map_name: &str) -> Result<Vec<HeatPoint>> {
        self.0
            .prepare(
                "SELECT kind,map_x,map_y,count(*) FROM combat_events e
                 JOIN matches m ON m.id=e.match_id WHERE m.map_name=? AND counted=1 AND map_x IS NOT NULL
                 GROUP BY kind,map_x,map_y ORDER BY kind,map_x,map_y",
            )?
            .query_map([map_name], |r| {
                Ok(HeatPoint {
                    kind: r.get(0)?,
                    map_x: r.get(1)?,
                    map_y: r.get(2)?,
                    count: r.get(3)?,
                })
            })?
            .collect()
    }
}

fn read_stats(db: &Connection, id: &str) -> Result<Option<Stats>> {
    db.query_row(
        "SELECT placement, kills, assists, participations, damage, survival_secs, rp_delta, rank_tier, rank_points
             FROM match_stats WHERE match_id=?",
        [id],
        |row| {
            Ok(Stats {
                placement: row.get(0)?,
                kills: row.get(1)?,
                assists: row.get(2)?,
                participations: row.get(3)?,
                damage: row.get(4)?,
                survival_secs: row.get(5)?,
                rp_delta: row.get(6)?,
                rank_tier: row.get(7)?,
                rank_points: row.get(8)?,
            }
            .sanitized())
        },
    )
    .optional()
}
