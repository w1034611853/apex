//! Match times are Unix milliseconds. Telemetry uses milliseconds from match start.
//! Coordinates use the selected map pack's coordinate system.
use rusqlite::{Connection, OptionalExtension, Result, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
mod hwapex;
pub use hwapex::*;
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    #[serde(default, deserialize_with = "trim_account_name")]
    pub account_name: String,
    pub teammate_1_name: Option<String>,
    pub teammate_2_name: Option<String>,
    #[serde(default)]
    pub needs_review: bool,
    #[serde(default)]
    pub review_note: Option<String>,
    #[serde(default)]
    pub review_snapshot_path: Option<String>,
    #[serde(default)]
    pub capture: String,
    #[serde(default)]
    pub shared_video: bool,
    #[serde(default)]
    pub video_start_ms: Option<i64>,
    #[serde(skip)]
    pub session_start_ms: Option<i64>,
    #[serde(default)]
    pub edited: bool,
    #[serde(default = "default_rp_source")]
    pub rp_source: String,
    #[serde(default)]
    pub manual_locks: String,
    #[serde(default = "default_rank_table_version")]
    pub rank_table_version: String,
}
fn canonical_mode(raw: &str, ranked_evidence: bool) -> &'static str {
    if ranked_evidence {
        return "ranked";
    }
    let lower = raw.to_ascii_lowercase();
    let compact: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
    if compact == "排位"
        || compact.contains("ranked")
        || compact.contains("排位赛")
        || compact.contains("排位賽")
    {
        "ranked"
    } else if [
        "pubs",
        "trios",
        "duos",
        "battleroyale",
        "三人组",
        "三人組",
        "双人组",
        "雙人組",
    ]
    .iter()
    .any(|name| compact.contains(name))
    {
        "pubs"
    } else if [
        "tdm",
        "control",
        "gunrun",
        "mixtape",
        "团队死斗",
        "團隊死鬥",
        "控制",
        "子弹时间",
        "子彈時間",
        "混战",
        "混戰",
    ]
    .iter()
    .any(|name| compact.contains(name))
    {
        "mixtape"
    } else if ["wildcard", "ltm", "外卡", "限时", "限時"]
        .iter()
        .any(|name| compact.contains(name))
    {
        "ltm"
    } else {
        "unknown"
    }
}

fn non_ranked_mode(mode: &str) -> bool {
    matches!(
        mode.to_ascii_lowercase().as_str(),
        "pubs" | "mixtape" | "ltm"
    )
}

fn default_rank_table_version() -> String {
    "current_v2".into()
}
fn default_rp_source() -> String {
    "unknown".into()
}
impl Default for Match {
    fn default() -> Self {
        Self {
            id: String::new(),
            started_at: 0,
            ended_at: None,
            map_name: String::new(),
            mode: String::new(),
            legend: String::new(),
            video_path: None,
            pack_id: None,
            status: String::new(),
            account_name: String::new(),
            teammate_1_name: None,
            teammate_2_name: None,
            needs_review: false,
            review_note: None,
            review_snapshot_path: None,
            capture: String::new(),
            shared_video: false,
            video_start_ms: Some(0),
            session_start_ms: None,
            edited: false,
            rp_source: default_rp_source(),
            manual_locks: String::new(),
            rank_table_version: default_rank_table_version(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct MatchDetails {
    pub map_name: String,
    pub legend: String,
    pub placement: Option<i64>,
    pub kills: Option<i64>,
    pub assists: Option<i64>,
    pub knocks: Option<i64>,
    pub damage: Option<i64>,
    pub rank_tier: Option<String>,
    pub rank_points: Option<i64>,
    pub rp_delta: Option<i64>,
    pub account_name: String,
}
fn deserialize_patch_field<'de, D, T>(
    deserializer: D,
) -> std::result::Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(Option::<T>::deserialize(deserializer)?))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct MatchDetailsPatch {
    pub base: MatchDetails,
    pub map_name: Option<String>,
    pub legend: Option<String>,
    #[serde(default, deserialize_with = "deserialize_patch_field")]
    pub placement: Option<Option<i64>>,
    #[serde(default, deserialize_with = "deserialize_patch_field")]
    pub kills: Option<Option<i64>>,
    #[serde(default, deserialize_with = "deserialize_patch_field")]
    pub assists: Option<Option<i64>>,
    #[serde(default, deserialize_with = "deserialize_patch_field")]
    pub knocks: Option<Option<i64>>,
    #[serde(default, deserialize_with = "deserialize_patch_field")]
    pub damage: Option<Option<i64>>,
    #[serde(default, deserialize_with = "deserialize_patch_field")]
    pub rank_tier: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_patch_field")]
    pub rank_points: Option<Option<i64>>,
    #[serde(default, deserialize_with = "deserialize_patch_field")]
    pub rp_delta: Option<Option<i64>>,
    pub account_name: Option<String>,
}

impl MatchDetailsPatch {
    fn is_empty(&self) -> bool {
        self.map_name.is_none()
            && self.legend.is_none()
            && self.placement.is_none()
            && self.kills.is_none()
            && self.assists.is_none()
            && self.knocks.is_none()
            && self.damage.is_none()
            && self.rank_tier.is_none()
            && self.rank_points.is_none()
            && self.rp_delta.is_none()
            && self.account_name.is_none()
    }

    fn locks(&self) -> Vec<&'static str> {
        let mut fields = Vec::new();
        if self.map_name.is_some() {
            fields.push("map_name");
        }
        if self.legend.is_some() {
            fields.push("legend");
        }
        if self.placement.is_some() {
            fields.push("placement");
        }
        if self.kills.is_some() {
            fields.push("kills");
        }
        if self.assists.is_some() {
            fields.push("assists");
        }
        if self.knocks.is_some() {
            fields.push("knocks");
        }
        if self.damage.is_some() {
            fields.push("damage");
        }
        if self.rank_tier.is_some() {
            fields.push("rank_tier");
        }
        if self.rank_points.is_some() {
            fields.push("rank_points");
        }
        if self.rp_delta.is_some() {
            fields.push("rp_delta");
        }
        if self.account_name.is_some() {
            fields.push("account_name");
        }
        fields
    }
}

fn trim_account_name<'de, D>(deserializer: D) -> std::result::Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(String::deserialize(deserializer)?.trim().to_owned())
}
const MATCH_SELECT: &str = "SELECT matches.id, matches.started_at, matches.ended_at, matches.map_name, matches.mode, matches.legend, matches.video_path, matches.pack_id, matches.status, TRIM(COALESCE(matches.account_name, '')), matches.teammate_1_name, matches.teammate_2_name, matches.needs_review, matches.review_note, matches.review_snapshot_path, matches.capture, matches.edited, matches.rp_source, matches.manual_locks, matches.rank_table_version,matches.video_start_ms, EXISTS(SELECT 1 FROM matches x WHERE x.id<>matches.id AND x.video_path=matches.video_path COLLATE NOCASE) FROM matches";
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
        account_name: row.get::<_, String>(9)?.trim().to_owned(),
        teammate_1_name: row.get(10)?,
        teammate_2_name: row.get(11)?,
        needs_review: row.get(12)?,
        review_note: row.get(13)?,
        review_snapshot_path: row.get(14)?,
        capture: row.get(15)?,
        edited: row.get(16)?,
        rp_source: row.get(17)?,
        manual_locks: row.get(18)?,
        rank_table_version: row.get(19)?,
        video_start_ms: row.get(20)?,
        shared_video: row.get(21)?,
        session_start_ms: None,
    })
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SquadMember {
    pub player_name: String,
    pub legend: Option<String>,
    pub is_local: bool,
    pub kills: Option<i64>,
    pub assists: Option<i64>,
    pub knocks: Option<i64>,
    pub damage: Option<i64>,
    pub survival_time_s: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Stats {
    pub placement: Option<i64>,
    pub kills: Option<i64>,
    pub assists: Option<i64>,
    #[serde(default)]
    pub knocks: Option<i64>,
    pub participations: Option<i64>,
    pub damage: Option<i64>,
    pub survival_secs: Option<i64>,
    pub rp_delta: Option<i64>,
    pub rank_tier: Option<String>,
    pub rank_points: Option<i64>,
}
fn rank_floor(tier: &str) -> Option<i64> {
    apex_rank::major_floor(tier)
}

fn division(rank_tier: &str) -> Option<i64> {
    match rank_tier.chars().last()? {
        'Ⅰ' => return Some(1),
        'Ⅱ' => return Some(2),
        'Ⅲ' => return Some(3),
        'Ⅳ' => return Some(4),
        _ => {}
    }
    match rank_tier
        .split_whitespace()
        .last()?
        .to_ascii_uppercase()
        .as_str()
    {
        "I" | "1" => Some(1),
        "II" | "2" => Some(2),
        "III" | "3" => Some(3),
        "IV" | "4" => Some(4),
        _ => None,
    }
}

fn minimum_rank_points(tier: Option<&str>) -> i64 {
    tier.and_then(rank_floor).unwrap_or(1000)
}

// Same division ranges as apex_vision::lobby. Never attach a new balance
// to a pre-match badge when the post-match pair cannot be verified.
fn valid_lobby_rank(tier: &str, points: i64) -> bool {
    apex_rank::bounds(tier).is_some_and(|(low, high)| (low..=high).contains(&points))
}

fn recent_rank_anchor(
    db: &Connection,
    account_name: &str,
    started_at: i64,
    session_start: Option<i64>,
) -> Result<Option<i64>> {
    let Some(session_start) = session_start else {
        return Ok(None);
    };
    let earliest = started_at
        .saturating_sub(2 * 60 * 60 * 1000)
        .max(session_start);
    // A closer, incomplete game must not be skipped by the ended_at filter.
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM matches WHERE capture='live' AND started_at<?2
         AND (ended_at>?2 OR (ended_at IS NULL AND started_at>=?3))
         AND TRIM(COALESCE(account_name,'')) IN ('',?1))",
        params![account_name, started_at, session_start],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(None);
    }
    let lobby = db
        .query_row(
            "SELECT observed_at,rank_points FROM lobby_rp_history
             WHERE account_name=?1 AND observed_at<=?2 AND observed_at>=?3
             ORDER BY observed_at DESC,id DESC LIMIT 1",
            params![account_name, started_at, earliest],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    let matched = db
        .query_row(
            "SELECT m.ended_at,CASE WHEN m.rp_source IN ('verified_ranked_page','lobby_diff') AND m.needs_review=0 AND m.edited=0 THEN s.rank_points END FROM matches m LEFT JOIN match_stats s ON s.match_id=m.id
             WHERE TRIM(COALESCE(m.account_name,''))=?1
             AND m.ended_at IS NOT NULL AND m.ended_at<=?2 AND m.ended_at>=?3
             AND LOWER(m.mode)='ranked' AND m.capture='live'
             ORDER BY m.ended_at DESC,m.id DESC LIMIT 1",
            params![account_name, started_at, earliest],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?)),
        )
        .optional()?;
    if let Some((at, points)) = matched
        && lobby.is_none_or(|(t, _)| at > t)
    {
        return Ok(points);
    }
    Ok(lobby.map(|(_, points)| points))
}

fn inferred_lobby_points(anchor: i64, delta: Option<i64>) -> Option<i64> {
    let points = anchor.checked_add(delta.filter(|delta| (-200..=600).contains(delta))?)?;
    apex_rank::tier_for_points(points, apex_rank::Language::English).map(|_| points)
}

fn plausible_rp_delta(stats: &Stats, value: Option<i64>) -> Option<i64> {
    value.filter(|delta| {
        *delta >= 0
            || stats.placement != Some(1)
                && !(stats.placement.is_some_and(|p| p <= 3)
                    && stats.kills.unwrap_or_default() + stats.assists.unwrap_or_default() > 0)
    })
}

impl Stats {
    fn sanitized(mut self, locks: &str) -> Self {
        let plausible = |value: Option<i64>, max: i64| value.filter(|v| (0..=max).contains(v));
        self.kills = plausible(self.kills, 60);
        self.assists = plausible(self.assists, 60);
        self.knocks = plausible(self.knocks, 60);
        self.participations = plausible(self.participations, 60);
        self.damage = plausible(self.damage, 30000);
        self.rank_points = self
            .rank_points
            .filter(|v| *v >= minimum_rank_points(self.rank_tier.as_deref()))
            .filter(|v| (0..=999_999).contains(v));
        if let Some(points) = self.rank_points
            && !(self.rank_tier.is_none() && field_locked(locks, "rank_tier"))
        {
            let language = self
                .rank_tier
                .as_deref()
                .map_or(apex_rank::Language::Simplified, apex_rank::language_of);
            if self
                .rank_tier
                .as_deref()
                .is_none_or(|tier| !apex_rank::contains(tier, points))
            {
                self.rank_tier = apex_rank::tier_for_points(points, language);
            }
        }
        self.rp_delta = plausible_rp_delta(&self, self.rp_delta);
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
    #[serde(default)]
    pub label: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackPoint {
    pub timestamp_ms: i64,
    pub map_x: f64,
    pub map_y: f64,
    pub confidence: f64,
    #[serde(default = "default_actor")]
    pub actor: String,
    #[serde(default)]
    pub segment_id: i64,
}
fn default_actor() -> String {
    "self".into()
}
impl Default for TrackPoint {
    fn default() -> Self {
        Self {
            timestamp_ms: 0,
            map_x: 0.,
            map_y: 0.,
            confidence: 0.,
            actor: default_actor(),
            segment_id: 0,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RingZone {
    pub round: i64,
    pub timestamp_ms: i64,
    pub center_x: f64,
    pub center_y: f64,
    pub radius: f64,
    pub kind: String,
    pub confidence: f64,
    #[serde(default = "default_ring_source")]
    pub source: String,
    #[serde(default)]
    pub closing_started_at_ms: Option<i64>,
    #[serde(default)]
    pub closed_at_ms: Option<i64>,
}
fn default_ring_source() -> String {
    "legacy".into()
}
impl Default for RingZone {
    fn default() -> Self {
        Self {
            round: 0,
            timestamp_ms: 0,
            center_x: 0.,
            center_y: 0.,
            radius: 0.,
            kind: String::new(),
            confidence: 0.,
            source: default_ring_source(),
            closing_started_at_ms: None,
            closed_at_ms: None,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]

pub struct Review {
    pub game: Match,
    pub stats: Option<Stats>,
    pub combat_events: Vec<CombatEvent>,
    pub track_points: Vec<TrackPoint>,
    pub ring_zones: Vec<RingZone>,
    #[serde(default)]
    pub squad_members: Vec<SquadMember>,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MatchListRow {
    pub squad_members: Vec<SquadMember>,
    pub game: Match,
    pub stats: Option<Stats>,
    pub deaths: usize,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountSummary {
    pub account_name: String,
    pub match_count: u64,
    pub latest_started_at: i64,
    pub latest_rank_tier: Option<String>,
    pub latest_rank_points: Option<i64>,
}
const MIGRATIONS: &[&str] = &[
    include_str!("001.sql"),
    include_str!("002.sql"),
    include_str!("003.sql"),
    include_str!("004.sql"),
    include_str!("005.sql"),
    include_str!("006.sql"),
    include_str!("007.sql"),
    include_str!("008.sql"),
    include_str!("009.sql"),
    include_str!("010.sql"),
    include_str!("011.sql"),
    include_str!("012.sql"),
    include_str!("013.sql"),
];
const CURRENT_SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

#[cfg(test)]
mod migration_tests;

fn migration_error(message: String) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR),
        Some(message),
    )
}

fn schema_version(db: &Connection) -> Result<i64> {
    let version = db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))?;
    if !(0..=CURRENT_SCHEMA_VERSION).contains(&version) {
        return Err(migration_error(format!(
            "无法读取数据库版本 {version}（本程序最高支持 {CURRENT_SCHEMA_VERSION}）。可能打开了旧版程序，请退出旧实例并启动最新版。"
        )));
    }
    Ok(version)
}

fn backup_before_upgrade(
    db: &Connection,
    backup: &Path,
    version: i64,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    use rusqlite::backup::{Backup, StepResult};
    if !backup.try_exists()? {
        // Publish only complete snapshots. Another process may win this race.
        let temp = tempfile::NamedTempFile::new_in(backup.parent().unwrap_or(Path::new(".")))?
            .into_temp_path();
        {
            let mut dest = Connection::open(&temp)?;
            let result = Backup::new(db, &mut dest)?.step(-1)?;
            if !matches!(result, StepResult::Done) {
                return Err("数据库正忙，请稍后重试".into());
            }
            // Keep the standalone backup independent of any WAL sidecars.
            dest.pragma_update(None, "journal_mode", "DELETE")?;
        }
        if let Err(e) = temp.persist_noclobber(backup)
            && e.error.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
    }
    // Never overwrite an existing backup or migrate past an unusable one.
    let copy = Connection::open_with_flags(backup, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if schema_version(&copy)? != version
        || copy.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))? != "ok"
    {
        return Err("备份版本或完整性校验失败".into());
    }
    Ok(())
}

fn validate_media_path(path: &Path, extensions: &[&str]) -> Result<()> {
    let valid_extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extensions
                .iter()
                .any(|allowed| extension.eq_ignore_ascii_case(allowed))
        });
    if !path.is_absolute()
        || !valid_extension
        || path
            .components()
            .any(|part| part == std::path::Component::ParentDir)
    {
        return Err(migration_error(format!(
            "拒绝删除不安全的媒体路径: {}",
            path.display()
        )));
    }
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.file_type().is_file() => Err(migration_error(format!(
            "拒绝删除非普通媒体文件: {}",
            path.display()
        ))),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(migration_error(format!(
            "无法校验媒体路径 {}: {error}",
            path.display()
        ))),
    }
}

fn remove_media_file(path: &Path, extensions: &[&str]) -> Result<()> {
    validate_media_path(path, extensions)?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(migration_error(format!(
            "删除媒体文件 {} 失败: {error}",
            path.display()
        ))),
    }
}

fn bookmark_event_id(timestamp_ms: i64, label: &str) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in label.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("bookmark-{timestamp_ms}-{hash:016x}")
}

fn read_sidecar_bookmarks(video_path: Option<&str>) -> Result<Vec<CombatEvent>> {
    let Some(video_path) = video_path.filter(|path| !path.is_empty()) else {
        return Ok(Vec::new());
    };
    let path = Path::new(video_path).with_extension("bookmarks.json");
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(migration_error(format!(
                "读取书签文件 {} 失败: {error}",
                path.display()
            )));
        }
    };
    let marks: Vec<(u64, String)> = match serde_json::from_slice(&bytes) {
        Ok(marks) => marks,
        Err(_) => return Ok(Vec::new()),
    };
    Ok(marks
        .into_iter()
        .filter_map(|(timestamp, label)| {
            let timestamp_ms = i64::try_from(timestamp).ok()?;
            let label = label.trim().to_owned();
            let label = if label.is_empty() {
                "高光书签".into()
            } else {
                label
            };
            Some(CombatEvent {
                id: bookmark_event_id(timestamp_ms, &label),
                timestamp_ms,
                kind: "bookmark".into(),
                confidence: 1.0,
                counted: false,
                label: Some(label),
                ..Default::default()
            })
        })
        .collect())
}

fn merge_bookmark_events(
    game: &Match,
    events: &mut Vec<CombatEvent>,
    mut bookmarks: Vec<CombatEvent>,
) {
    // Source timestamps are absolute. Without an offset we cannot assign sidecar marks.
    let in_window = |event: &CombatEvent| {
        game.video_start_ms.is_some_and(|start| {
            event.timestamp_ms >= start
                && game.ended_at.is_none_or(|end| {
                    event.timestamp_ms < start.saturating_add(end.saturating_sub(game.started_at))
                })
        })
    };
    events.retain(|event| event.kind != "bookmark" || in_window(event));
    bookmarks.retain(in_window);
    if bookmarks.is_empty() {
        return;
    }
    let mut ids: std::collections::HashSet<String> =
        events.iter().map(|event| event.id.clone()).collect();
    let mut keys: std::collections::HashSet<(i64, String)> = events
        .iter()
        .filter(|event| event.kind == "bookmark")
        .map(|event| (event.timestamp_ms, event.label.clone().unwrap_or_default()))
        .collect();
    for event in bookmarks {
        let key = (event.timestamp_ms, event.label.clone().unwrap_or_default());
        if ids.insert(event.id.clone()) && keys.insert(key) {
            events.push(event);
        }
    }
    events.sort_by(|a, b| {
        a.timestamp_ms
            .cmp(&b.timestamp_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
}

pub struct Store(Connection, std::collections::HashMap<String, i64>);
impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut db = Connection::open(path.as_ref())?;
        db.pragma_update(None, "foreign_keys", true)?;
        let version = schema_version(&db)?;
        if version == CURRENT_SCHEMA_VERSION {
            return Ok(Self(db, Default::default()));
        }
        if version > 0 {
            let file = db.path().map(Path::new).unwrap_or(path.as_ref());
            if !file.as_os_str().is_empty() {
                let backup = file.with_added_extension(format!("pre-v{version}.bak"));
                backup_before_upgrade(&db, &backup, version).map_err(|error| {
                    migration_error(format!(
                        "升级前备份失败，已停止迁移（{}）：{error}",
                        backup.display()
                    ))
                })?;
            }
        }
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // Another opener may have finished the migration while we were backing up.
        let locked_version = schema_version(&tx)?;
        if locked_version != version && locked_version != CURRENT_SCHEMA_VERSION {
            return Err(migration_error("数据库版本已改变，请重试升级".into()));
        }
        for sql in &MIGRATIONS[locked_version as usize..] {
            tx.execute_batch(sql)?;
        }
        tx.commit()?;
        Ok(Self(db, Default::default()))
    }
    /// Insert or replace a complete snapshot. Omitted telemetry is removed.
    pub fn save(&mut self, bundle: &Review) -> Result<()> {
        let tx = self.0.transaction()?;
        let m = &bundle.game;
        let detected_mode = canonical_mode(&m.mode, false);
        let ranked_evidence = bundle.stats.as_ref().is_some_and(|stats| {
            stats.rank_points.is_some()
                || stats.rank_tier.is_some()
                || stats
                    .rp_delta
                    .is_some_and(|delta| delta != 0 || !non_ranked_mode(detected_mode))
        });
        let mode = canonical_mode(
            &m.mode,
            ranked_evidence
                && (!non_ranked_mode(detected_mode) || m.rp_source == "verified_ranked_page"),
        );
        let review_note = if non_ranked_mode(mode) {
            m.review_note.as_deref().map(|note| {
                note.split('；')
                    .filter(|note| !note.is_empty() && *note != "排位分待核对")
                    .collect::<Vec<_>>()
                    .join("；")
            })
        } else {
            m.review_note.clone()
        };
        let review_note = review_note.filter(|note| !note.is_empty());
        let needs_review = if non_ranked_mode(mode) && review_note != m.review_note {
            review_note.is_some()
        } else {
            m.needs_review
        };
        let mut account_name = m.account_name.trim().to_owned();
        if account_name.is_empty() {
            account_name = tx
                .query_row(
                    "SELECT account_name FROM matches WHERE id=?",
                    [&m.id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten()
                .unwrap_or_default()
                .trim()
                .to_owned();
        }
        let mut ranked_stats = bundle.stats.clone();
        let mut rp_source: String = if m.rp_source.trim().is_empty() {
            "unknown".into()
        } else {
            m.rp_source.trim().into()
        };
        if m.capture == "live"
            && !m.edited
            && mode == "ranked"
            && matches!(
                rp_source.as_str(),
                "legend_select_badge" | "ranked_breakdown"
            )
            && !account_name.is_empty()
            && let Some(stats) = ranked_stats.as_mut()
            && let Some(anchor) =
                recent_rank_anchor(&tx, &account_name, m.started_at, m.session_start_ms)?
        {
            if rp_source == "legend_select_badge"
                && stats.rank_points.is_none()
                && let Some(badge) = stats.rank_tier.as_deref()
            {
                if let Some((tier, points)) = apex_rank::reconcile_badge_with_anchor(
                    anchor,
                    stats.rp_delta,
                    badge,
                    apex_rank::language_of(badge),
                ) {
                    stats.rank_tier = Some(tier);
                    if let Some(points) = points {
                        stats.rank_points = Some(points);
                        rp_source = "estimated_from_anchor".into();
                    }
                }
            } else if rp_source == "ranked_breakdown"
                && stats.rank_points.is_none()
                && let Some(points) = inferred_lobby_points(anchor, stats.rp_delta)
                && stats
                    .rank_tier
                    .as_deref()
                    .is_none_or(|tier| apex_rank::contains(tier, points))
            {
                stats.rank_points = Some(points);
                rp_source = "estimated_from_anchor".into();
            }
        }
        tx.execute("DELETE FROM matches WHERE id=?", [&m.id])?;
        tx.execute(
            "INSERT INTO matches
                (id, started_at, ended_at, map_name, mode, legend, video_path, pack_id, status, account_name, teammate_1_name, teammate_2_name, needs_review, review_note, review_snapshot_path,capture,edited,rp_source,manual_locks,rank_table_version,video_start_ms)
                VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![
                m.id,
                m.started_at,
                m.ended_at,
                m.map_name,
                mode,
                m.legend,
                m.video_path,
                m.pack_id,
                m.status,
                account_name,
                m.teammate_1_name,
                m.teammate_2_name,
                needs_review,
                review_note,
                m.review_snapshot_path,
                if m.id.starts_with("demo-") {"demo"} else {&m.capture},
                m.edited,
                if non_ranked_mode(mode) { "unknown".into() } else { rp_source },
                m.manual_locks,
                m.rank_table_version,
                m.video_start_ms
            ],
        )?;
        {
            let mut stmt=tx.prepare("INSERT INTO match_stats
                (match_id, placement, kills, assists, participations, damage, survival_secs, rp_delta, rank_tier, rank_points, knocks)
                VALUES (?,?,?,?,?,?,?,?,?,?,?)")?;
            for v in ranked_stats.iter().cloned().map(|stats| {
                let mut stats = if m.rank_table_version == "legacy_v1" {
                    stats
                } else {
                    stats.sanitized(&m.manual_locks)
                };
                if non_ranked_mode(mode) {
                    stats.rp_delta = None;
                    stats.rank_tier = None;
                    stats.rank_points = None;
                }
                stats
            }) {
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
                    v.rank_points,
                    v.knocks
                ])?;
            }
        }
        {
            let mut events = bundle.combat_events.clone();
            merge_bookmark_events(
                m,
                &mut events,
                read_sidecar_bookmarks(m.video_path.as_deref())?,
            );
            let mut stmt = tx.prepare(
                "INSERT INTO combat_events
                (match_id, id, timestamp_ms, kind, map_x, map_y, confidence, counted, label)
                VALUES (?,?,?,?,?,?,?,?,?)",
            )?;
            for v in &events {
                stmt.execute(params![
                    m.id,
                    v.id,
                    v.timestamp_ms,
                    v.kind,
                    v.map_x,
                    v.map_y,
                    v.confidence,
                    v.counted,
                    v.label
                ])?;
            }
        }
        {
            let mut stmt = tx.prepare(
                "INSERT INTO track_points
                (match_id, timestamp_ms, map_x, map_y, confidence, actor, segment_id)
                VALUES (?,?,?,?,?,?,?)",
            )?;
            for v in bundle.track_points.iter() {
                stmt.execute(params![
                    m.id,
                    v.timestamp_ms,
                    v.map_x,
                    v.map_y,
                    v.confidence,
                    v.actor,
                    v.segment_id
                ])?;
            }
        }
        {
            let mut stmt = tx.prepare(
                "INSERT INTO ring_zones
                (match_id, round, timestamp_ms, center_x, center_y, radius, kind, confidence, source, closing_started_at_ms, closed_at_ms)
                VALUES (?,?,?,?,?,?,?,?,?,?,?)",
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
                    v.confidence,
                    v.source,
                    v.closing_started_at_ms,
                    v.closed_at_ms
                ])?;
            }
        }

        {
            let mut stmt = tx.prepare(
                "INSERT INTO match_squad_members
                (match_id,slot,player_name,legend,is_local,kills,assists,knocks,damage,survival_time_s)
                VALUES (?,?,?,?,?,?,?,?,?,?)",
            )?;
            for (slot, member) in bundle.squad_members.iter().enumerate() {
                stmt.execute(params![
                    m.id,
                    slot as i64,
                    member.player_name,
                    member.legend,
                    member.is_local && !bundle.squad_members[..slot].iter().any(|m| m.is_local),
                    member.kills,
                    member.assists,
                    member.knocks,
                    member.damage,
                    member.survival_time_s,
                ])?;
            }
        }

        let enqueued = hwapex::enqueue_for_match(&tx, &m.id)?;
        tx.commit()?;
        if enqueued {
            self.notify_hwapex_outbox();
        }
        Ok(())
    }

    pub fn update_match_ranked_stats(
        &mut self,
        id: &str,
        rank_tier: Option<&str>,
        rank_points: Option<i64>,
        rp_delta: Option<i64>,
    ) -> Result<bool> {
        self.update_match_ranked_stats_for_account(id, rank_tier, rank_points, rp_delta, None)
    }

    pub fn update_match_ranked_stats_for_account(
        &mut self,
        id: &str,
        rank_tier: Option<&str>,
        rank_points: Option<i64>,
        rp_delta: Option<i64>,
        account_name: Option<&str>,
    ) -> Result<bool> {
        let source = if rank_tier.is_some()
            && rank_points.is_some()
            && rp_delta.is_some()
            && !self
                .0
                .query_row("SELECT mode FROM matches WHERE id=?", [id], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?
                .is_some_and(|mode| non_ranked_mode(&mode))
        {
            "verified_ranked_page"
        } else {
            "ranked_breakdown"
        };
        self.update_match_ranked_stats_with_source_for_account(
            id,
            rank_tier,
            rank_points,
            rp_delta,
            account_name,
            source,
            false,
        )
    }

    pub fn update_match_ranked_stats_with_source_for_account(
        &mut self,
        id: &str,
        rank_tier: Option<&str>,
        rank_points: Option<i64>,
        rp_delta: Option<i64>,
        account_name: Option<&str>,
        source: &str,
        review_required: bool,
    ) -> Result<bool> {
        let tx = self.0.transaction()?;
        let mode = tx
            .query_row("SELECT mode FROM matches WHERE id=?", [id], |row| {
                row.get::<_, String>(0)
            })
            .optional()?
            .unwrap_or_default();
        if non_ranked_mode(&mode)
            && (source != "verified_ranked_page" || rp_delta.is_none() || review_required)
        {
            return Ok(false);
        }
        let current = read_stats(&tx, id)?.unwrap_or_default();
        let current_source = tx
            .query_row("SELECT rp_source FROM matches WHERE id=?", [id], |row| {
                row.get::<_, String>(0)
            })
            .optional()?
            .unwrap_or_else(|| "unknown".into());
        let manual_locks = tx
            .query_row("SELECT manual_locks FROM matches WHERE id=?", [id], |row| {
                row.get::<_, String>(0)
            })
            .optional()?
            .unwrap_or_default();
        if current_source == "manual"
            || ["rank_tier", "rank_points", "rp_delta", "rp_source"]
                .iter()
                .any(|field| field_locked(&manual_locks, field))
        {
            return Ok(false);
        }
        let protect_verified = current_source == "verified_ranked_page"
            && source != "verified_ranked_page"
            && current.rp_delta.is_some();
        let corroborated_conflict = rank_points.is_some()
            && rank_points == current.rank_points
            && rank_tier == current.rank_tier.as_deref()
            && rp_delta.is_some()
            && rp_delta != current.rp_delta;
        // A delta-only follow-up cannot authenticate a previously estimated balance.
        let estimated = current_source == "estimated_from_anchor";
        let clear_estimate = estimated
            && rank_points.is_none()
            && (source == "verified_ranked_page"
                || rp_delta.is_some_and(|v| Some(v) != current.rp_delta));
        let clear_tier = clear_estimate && rank_tier.is_none();
        let clear_rank_points = clear_estimate
            || matches!(
                current_source.as_str(),
                "legend_select_badge" | "ranked_breakdown"
            ) && matches!(source, "verified_ranked_page" | "ranked_breakdown")
                && rank_tier.is_some()
                && rank_points.is_none()
                && current.rank_points.is_some_and(|points| {
                    rank_tier.is_some_and(|tier| !apex_rank::contains(tier, points))
                });
        let rank = Stats {
            rank_tier: rank_tier
                .map(str::to_owned)
                .or_else(|| current.rank_tier.clone().filter(|_| !clear_tier)),
            rank_points: if clear_rank_points {
                None
            } else {
                rank_points.or(current.rank_points)
            },
            ..Default::default()
        }
        .sanitized(&manual_locks);
        let rank_tier = if protect_verified {
            current.rank_tier.clone()
        } else {
            rank.rank_tier
        };
        let rank_points = if protect_verified {
            current.rank_points
        } else {
            rank.rank_points
        };
        let rp_delta = if protect_verified {
            current.rp_delta
        } else {
            plausible_rp_delta(&current, rp_delta)
        };
        let source = rp_delta.map(|_| {
            if protect_verified || (estimated && source != "verified_ranked_page") {
                current_source.as_str()
            } else {
                match source {
                    "verified_ranked_page" => "verified_ranked_page",
                    _ => "ranked_breakdown",
                }
            }
        });
        let stats_changed = tx.execute(
            "UPDATE match_stats SET
                rank_tier=CASE WHEN ?6 THEN NULL ELSE COALESCE(?2,rank_tier) END,
                rank_points=CASE WHEN ?5 THEN NULL ELSE COALESCE(?3,rank_points) END,
                rp_delta=COALESCE(?4,rp_delta)
             WHERE match_id=?1 AND ((?2 IS NOT NULL AND rank_tier IS NOT ?2)
                OR (?3 IS NOT NULL AND rank_points IS NOT ?3)
                OR (?6 AND rank_tier IS NOT NULL) OR (?5 AND rank_points IS NOT NULL)
                OR (?4 IS NOT NULL AND rp_delta IS NOT ?4))",
            params![
                id,
                rank_tier,
                rank_points,
                rp_delta,
                clear_rank_points,
                clear_tier
            ],
        )? > 0;
        let source_changed = tx.execute(
            "UPDATE matches SET rp_source=?2 WHERE id=?1 AND ?2 IS NOT NULL AND rp_source IS NOT ?2",
            params![id, source],
        )? > 0;
        let account_changed = account_name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(|name| {
                tx.execute(
                    "UPDATE matches SET account_name=?2 WHERE id=?1 AND TRIM(COALESCE(account_name,''))=''",
                    params![id, name],
                )
            })
            .transpose()?
            .unwrap_or_default() > 0;
        let review_changed = if review_required && (!protect_verified || corroborated_conflict) {
            update_rp_review_note(&tx, id, false, true)?
        } else if !protect_verified && source == Some("verified_ranked_page") {
            update_rp_review_note(&tx, id, true, false)?
        } else {
            false
        };
        let changed = stats_changed || source_changed || account_changed || review_changed;
        if changed {
            tx.execute("UPDATE matches SET mode='Ranked' WHERE id=?1", [id])?;
        }
        if clear_tier {
            hwapex::cancel_pending(&tx, id)?;
        }
        let enqueued = changed && !review_required && hwapex::enqueue_for_match(&tx, id)?;
        tx.commit()?;
        if enqueued {
            self.notify_hwapex_outbox();
        }
        Ok(changed)
    }

    pub fn patch_match_details(&mut self, id: &str, patch: &MatchDetailsPatch) -> Result<bool> {
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let Some(game) = tx
            .query_row(&format!("{MATCH_SELECT} WHERE id=?"), [id], decode_match)
            .optional()?
        else {
            return Ok(false);
        };
        if patch.is_empty() {
            return Ok(true);
        }
        let current = read_stats(&tx, id)?.unwrap_or_default();
        let base = &patch.base;
        let conflict = (patch.map_name.is_some() && game.map_name != base.map_name)
            || (patch.legend.is_some() && game.legend != base.legend)
            || (patch.account_name.is_some() && game.account_name != base.account_name.trim())
            || (patch.placement.is_some() && current.placement != base.placement)
            || (patch.kills.is_some() && current.kills != base.kills)
            || (patch.assists.is_some() && current.assists != base.assists)
            || (patch.knocks.is_some() && current.knocks != base.knocks)
            || (patch.damage.is_some() && current.damage != base.damage)
            || (patch.rank_tier.is_some()
                && current.rank_tier.as_deref()
                    != base
                        .rank_tier
                        .as_deref()
                        .map(str::trim)
                        .filter(|v| !v.is_empty()))
            || (patch.rank_points.is_some() && current.rank_points != base.rank_points)
            || (patch.rp_delta.is_some() && current.rp_delta != base.rp_delta);
        if conflict {
            return Err(rusqlite::Error::InvalidParameterName(
                "对局的这些字段已被其他识别结果更新，请重新打开编辑后再保存".into(),
            ));
        }

        let mut stats = current.clone();
        if let Some(value) = patch.placement {
            stats.placement = value;
        }
        if let Some(value) = patch.kills {
            stats.kills = value;
        }
        if let Some(value) = patch.assists {
            stats.assists = value;
        }
        if let Some(value) = patch.knocks {
            stats.knocks = value;
        }
        if let Some(value) = patch.damage {
            stats.damage = value;
        }
        if let Some(value) = &patch.rank_tier {
            stats.rank_tier = value
                .as_deref()
                .map(str::trim)
                .filter(|tier| !tier.is_empty())
                .map(str::to_owned);
        }
        if let Some(value) = patch.rank_points {
            stats.rank_points = value;
        }
        if let Some(value) = patch.rp_delta {
            stats.rp_delta = value;
        }
        let dirty = patch.locks();
        let rank_dirty = dirty
            .iter()
            .any(|field| matches!(*field, "rank_tier" | "rank_points" | "rp_delta"));
        let mut locks: Vec<String> = game
            .manual_locks
            .split(',')
            .filter(|field| !field.is_empty())
            .map(str::to_owned)
            .collect();
        for field in dirty {
            if !locks.iter().any(|locked| locked == field) {
                locks.push(field.into());
            }
        }
        let locks = locks.join(",");
        let legacy = game.rank_table_version == "legacy_v1";
        if non_ranked_mode(&game.mode)
            && (patch.rank_tier.is_some()
                || patch.rank_points.is_some()
                || patch.rp_delta.is_some())
        {
            stats.rank_tier = None;
            stats.rank_points = None;
            stats.rp_delta = None;
        }
        if !legacy
            && (stats
                .rank_points
                .is_some_and(|points| points < minimum_rank_points(stats.rank_tier.as_deref()))
                || stats.rank_tier.as_deref().is_some_and(|tier| {
                    stats
                        .rank_points
                        .is_some_and(|points| !apex_rank::contains(tier, points))
                }))
        {
            return Err(rusqlite::Error::InvalidParameterName(
                "总 RP 与所选段位不符，低于 1000 请明确选择菜鸟段位".into(),
            ));
        }
        if !legacy {
            let sanitized = stats.clone().sanitized(&locks);
            if sanitized.rp_delta != stats.rp_delta {
                return Err(rusqlite::Error::InvalidParameterName(
                    "RP 变化与排名和击杀数据冲突".into(),
                ));
            }
            stats = sanitized;
        }

        let map_name = patch.map_name.as_deref().map(str::trim);
        let legend = patch.legend.as_deref().map(str::trim);
        let account_name = patch.account_name.as_deref().map(str::trim);
        tx.execute(
            "UPDATE matches SET map_name=COALESCE(?2,map_name),
                legend=COALESCE(?3,legend),account_name=COALESCE(?4,account_name),
                edited=1,rp_source=?5,manual_locks=?6,needs_review=0,review_note=NULL
             WHERE id=?1",
            params![
                id,
                map_name,
                legend,
                account_name,
                if rank_dirty {
                    "manual"
                } else {
                    &game.rp_source
                },
                locks
            ],
        )?;
        tx.execute(
            "INSERT INTO match_stats
                (match_id,placement,kills,assists,knocks,damage,rank_tier,rank_points,rp_delta)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(match_id) DO UPDATE SET
                placement=excluded.placement,kills=excluded.kills,assists=excluded.assists,
                knocks=excluded.knocks,damage=excluded.damage,rank_tier=excluded.rank_tier,
                rank_points=excluded.rank_points,rp_delta=excluded.rp_delta",
            params![
                id,
                stats.placement,
                stats.kills,
                stats.assists,
                stats.knocks,
                stats.damage,
                stats.rank_tier,
                stats.rank_points,
                stats.rp_delta
            ],
        )?;
        hwapex::cancel_pending(&tx, id)?;
        tx.commit()?;
        Ok(true)
    }

    pub fn update_match_details(&mut self, id: &str, details: &MatchDetails) -> Result<bool> {
        self.write_match_details(id, details, false)
    }

    /// Full edit form. A null rank field explicitly removes the stored value.
    pub fn replace_match_details(&mut self, id: &str, details: &MatchDetails) -> Result<bool> {
        self.write_match_details(id, details, true)
    }

    fn write_match_details(
        &mut self,
        id: &str,
        details: &MatchDetails,
        replace: bool,
    ) -> Result<bool> {
        let tx = self.0.transaction()?;
        let changed = tx.execute(
            "UPDATE matches SET map_name=?2, legend=?3, account_name=?4,
                edited=1, rp_source='manual',
                manual_locks='map_name,legend,placement,kills,assists,knocks,damage,rank_tier,rank_points,rp_delta,account_name',
                needs_review=0, review_note=NULL WHERE id=?1",
            params![
                id,
                details.map_name.trim(),
                details.legend.trim(),
                details.account_name.trim()
            ],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        let current = read_stats(&tx, id)?.unwrap_or_default();
        let mut details = details.clone();
        if !replace && details.rank_tier.as_deref() != Some("") {
            details.rank_tier = details.rank_tier.or_else(|| current.rank_tier.clone());
            details.rank_points = details.rank_points.or(current.rank_points);
        }
        let (legacy, mode): (bool, String) = tx.query_row(
            "SELECT rank_table_version='legacy_v1',mode FROM matches WHERE id=?",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if non_ranked_mode(&mode) {
            details.rank_tier = None;
            details.rank_points = None;
            details.rp_delta = None;
        }
        if !legacy
            && (details
                .rank_points
                .is_some_and(|p| p < minimum_rank_points(details.rank_tier.as_deref()))
                || details.rank_tier.as_deref().is_some_and(|tier| {
                    details
                        .rank_points
                        .is_some_and(|points| !apex_rank::contains(tier, points))
                }))
        {
            return Err(rusqlite::Error::InvalidParameterName(
                "总 RP 与所选段位不符，低于 1000 请明确选择菜鸟段位".into(),
            ));
        }
        let stats = Stats {
            placement: details.placement,
            kills: details.kills,
            assists: details.assists,
            knocks: details.knocks,
            damage: details.damage,
            rank_tier: details
                .rank_tier
                .as_deref()
                .map(str::trim)
                .filter(|tier| !tier.is_empty())
                .map(str::to_owned),
            rank_points: details.rank_points,
            rp_delta: details.rp_delta,
            ..current
        };
        let stats = if legacy {
            stats
        } else {
            stats.sanitized("rank_tier,rank_points,rp_delta")
        };
        if stats.rp_delta != details.rp_delta {
            return Err(rusqlite::Error::InvalidParameterName(
                "RP 变化与排名和击杀数据冲突".into(),
            ));
        }
        hwapex::cancel_pending(&tx, id)?;
        tx.execute(
            "INSERT INTO match_stats
                (match_id,placement,kills,assists,knocks,damage,rank_tier,rank_points,rp_delta)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(match_id) DO UPDATE SET
                placement=excluded.placement,kills=excluded.kills,assists=excluded.assists,
                knocks=excluded.knocks,damage=excluded.damage,rank_tier=excluded.rank_tier,
                rank_points=excluded.rank_points,rp_delta=excluded.rp_delta",
            params![
                id,
                stats.placement,
                stats.kills,
                stats.assists,
                stats.knocks,
                stats.damage,
                stats.rank_tier,
                stats.rank_points,
                stats.rp_delta
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn attach_review_snapshot(&self, id: &str, path: &str) -> Result<()> {
        self.0.execute("UPDATE matches SET review_snapshot_path=?2 WHERE id=?1 AND needs_review=1 AND review_snapshot_path IS NULL",params![id,path])?;
        Ok(())
    }

    pub fn protected_balance_conflict(
        &mut self,
        id: &str,
        tier: &str,
        points: i64,
    ) -> Result<bool> {
        let tx = self.0.transaction()?;
        let Some((source, locks)) = tx
            .query_row(
                "SELECT rp_source,manual_locks FROM matches WHERE id=?",
                [id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
        else {
            return Ok(false);
        };
        let protected = matches!(source.as_str(), "manual" | "verified_ranked_page")
            || ["rank_tier", "rank_points", "rp_delta", "rp_source"]
                .iter()
                .any(|key| field_locked(&locks, key));
        let conflict = protected
            && read_stats(&tx, id)?.is_some_and(|v| {
                v.rank_points.is_some_and(|p| p != points)
                    || v.rank_tier.as_deref().is_some_and(|t| t != tier)
            });
        if conflict {
            update_rp_review_note(&tx, id, false, true)?;
        }
        tx.commit()?;
        Ok(conflict)
    }
    pub fn apply_lobby_differential(
        &mut self,
        id: &str,
        rank_tier: &str,
        rank_points: i64,
        diff: i64,
    ) -> Result<bool> {
        let tx = self.0.transaction()?;
        let current = read_stats(&tx, id)?.unwrap_or_default();
        let (source, locks, mode): (String, String, String) = tx
            .query_row(
                "SELECT rp_source,manual_locks,mode FROM matches WHERE id=?",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .unwrap_or_else(|| ("unknown".into(), String::new(), String::new()));
        if non_ranked_mode(&mode) {
            return Ok(false);
        }
        if diff == 0
            && current.rank_tier.is_none()
            && current.rank_points.is_none()
            && current.rp_delta.is_none()
        {
            return Ok(false);
        }
        let tier = rank_tier.trim();
        let trusted = valid_lobby_rank(tier, rank_points);
        let protected = matches!(source.as_str(), "manual" | "verified_ranked_page")
            || ["rank_tier", "rank_points", "rp_delta", "rp_source"]
                .iter()
                .any(|key| field_locked(&locks, key));
        if protected {
            let conflict = !trusted
                || current.rank_tier.as_deref().is_some_and(|v| v != tier)
                || current.rank_points.is_some_and(|v| v != rank_points)
                || current.rp_delta.is_some_and(|v| v != diff);
            let changed = conflict && update_rp_review_note(&tx, id, false, true)?;
            tx.commit()?;
            return Ok(changed);
        }
        let mismatch = current
            .rp_delta
            .is_some_and(|ocr_delta| (ocr_delta - diff).abs() > 5);
        let delta = if mismatch {
            Some(diff)
        } else {
            Some(current.rp_delta.unwrap_or(diff))
        };
        let next_source = if current.rp_delta.is_none()
            || mismatch
            || (trusted && source == "estimated_from_anchor")
        {
            "lobby_diff"
        } else {
            source.as_str()
        };
        let stats_changed = trusted
            && tx.execute(
                "UPDATE match_stats SET rank_tier=?2,rank_points=?3,rp_delta=COALESCE(?4,rp_delta)
             WHERE match_id=?1 AND (rank_tier IS NOT ?2 OR rank_points IS NOT ?3
                OR (?4 IS NOT NULL AND rp_delta IS NOT ?4))",
                params![id, tier, rank_points, delta],
            )? > 0;
        let source_changed = tx.execute(
            "UPDATE matches SET rp_source=?2 WHERE id=?1 AND rp_source IS NOT ?2",
            params![id, next_source],
        )? > 0;
        let note_changed =
            update_rp_review_note(&tx, id, trusted && delta.is_some(), !trusted || mismatch)?;
        let changed = stats_changed || source_changed || note_changed;
        if trusted && changed {
            tx.execute("UPDATE matches SET mode='Ranked' WHERE id=?1", [id])?;
        }
        let enqueued = (changed || !trusted || mismatch) && hwapex::enqueue_for_match(&tx, id)?;
        tx.commit()?;
        if enqueued {
            self.notify_hwapex_outbox();
        }
        Ok(changed)
    }

    pub fn record_lobby_rank(
        &mut self,
        account_name: &str,
        rank_tier: &str,
        rank_points: i64,
        observed_at: i64,
    ) -> Result<bool> {
        let previous = self.1.get(account_name.trim()).copied();
        self.record_session_lobby_rank(account_name, rank_tier, rank_points, observed_at, previous)
    }

    /// Only a preceding observation from this recording session may anchor a gap.
    pub fn record_session_lobby_rank(
        &mut self,
        account_name: &str,
        rank_tier: &str,
        rank_points: i64,
        observed_at: i64,
        previous_at: Option<i64>,
    ) -> Result<bool> {
        let account_name = account_name.trim();
        let rank_tier = rank_tier.trim();
        if !valid_lobby_rank(rank_tier, rank_points) {
            return Ok(false);
        }
        let tx = self.0.transaction()?;
        let previous = tx
            .query_row(
                "SELECT id,observed_at,rank_tier,rank_points FROM lobby_rp_history
                 WHERE account_name=? ORDER BY observed_at DESC,id DESC LIMIT 1",
                [account_name],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?;
        if let Some((id, _, _, _)) = previous.as_ref()
            && previous
                .as_ref()
                .is_some_and(|(_, _, tier, points)| tier == rank_tier && *points == rank_points)
        {
            tx.execute(
                "UPDATE lobby_rp_history SET observed_at=?2 WHERE id=?1",
                params![id, observed_at],
            )?;
            tx.commit()?;
            self.1.insert(account_name.into(), observed_at);
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO lobby_rp_history(account_name,observed_at,rank_tier,rank_points)
             VALUES (?,?,?,?)",
            params![account_name, observed_at, rank_tier, rank_points],
        )?;
        let backfilled = if previous
            .as_ref()
            .is_some_and(|(_, before_at, before_tier, _)| {
                apex_rank::major_floor(before_tier) == apex_rank::major_floor(rank_tier)
                    && Some(*before_at) == previous_at
                    && *before_at < observed_at
            }) {
            backfill_unique_lobby_gap(
                &tx,
                account_name,
                rank_tier,
                previous.as_ref().unwrap().1,
                previous.as_ref().unwrap().3,
                observed_at,
                rank_points,
            )?
        } else {
            None
        };
        let enqueued = match backfilled {
            Some(id) => hwapex::enqueue_for_match(&tx, &id)?,
            None => false,
        };
        tx.commit()?;
        self.1.insert(account_name.into(), observed_at);
        if enqueued {
            self.notify_hwapex_outbox();
        }
        Ok(true)
    }

    pub fn latest_lobby_rank(&self, account_name: &str) -> Result<Option<(String, i64, i64)>> {
        self.0
            .query_row(
                "SELECT rank_tier,rank_points,observed_at FROM lobby_rp_history
                 WHERE account_name=? ORDER BY observed_at DESC,id DESC LIMIT 1",
                [account_name.trim()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
    }

    pub fn backfill_session_account(&mut self, ids: &[String], account_name: &str) -> Result<u64> {
        let tx = self.0.transaction()?;
        let mut changed = 0;
        let mut enqueued = false;
        for id in ids {
            let updated = tx.execute(
                "UPDATE matches SET account_name=?2 WHERE id=?1 AND edited=0
                 AND (','||COALESCE(manual_locks,'')||',') NOT LIKE '%,account_name,%'
                 AND TRIM(COALESCE(account_name,''))='' AND ?2<>''",
                params![id, account_name.trim()],
            )?;
            if updated == 0 {
                continue;
            }
            changed += updated;
            enqueued |= hwapex::enqueue_for_match(&tx, id)?;
        }
        tx.commit()?;
        if enqueued {
            self.notify_hwapex_outbox();
        }
        Ok(changed as u64)
    }

    pub fn delete_match(&self, id: &str, delete_video_file: bool) -> Result<bool> {
        Ok(self.delete_match_status(id, delete_video_file)? != "missing")
    }
    pub fn delete_match_status(&self, id: &str, delete_video_file: bool) -> Result<&'static str> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.0,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let Some((video, snapshot, capture, refs, snapshot_refs)) = tx.query_row(
            "SELECT video_path,review_snapshot_path,capture,
            (SELECT COUNT(*) FROM matches x WHERE x.id<>m.id AND x.video_path=m.video_path COLLATE NOCASE),
            (SELECT COUNT(*) FROM matches x WHERE x.id<>m.id AND x.review_snapshot_path=m.review_snapshot_path COLLATE NOCASE)
            FROM matches m WHERE id=?", [id],
            |r| Ok((
                r.get::<_,Option<String>>(0)?,
                r.get::<_,Option<String>>(1)?,
                r.get::<_,String>(2)?,
                r.get::<_,i64>(3)?,
                r.get::<_,i64>(4)?,
            )),
        ).optional()? else {return Ok("missing")};
        let protected =
            delete_video_file && (refs > 0 || !matches!(capture.as_str(), "live" | "import"));
        let delete_video_file = delete_video_file && !protected;
        let snapshot = snapshot.filter(|_| snapshot_refs == 0);
        if delete_video_file {
            if let Some(path) = &video {
                let path = Path::new(path);
                validate_media_path(path, &["mp4"])?;
                validate_media_path(&path.with_extension("bookmarks.json"), &["json"])?;
            }
            if let Some(path) = &snapshot {
                validate_media_path(Path::new(path), &["jpg", "jpeg", "png"])?;
            }
        }
        hwapex::cancel_pending(&tx, id)?;
        let deleted = tx.execute("DELETE FROM matches WHERE id=?", [id])? > 0;
        tx.commit()?;
        if !deleted {
            return Ok("missing");
        }
        if protected {
            return Ok("protected");
        }
        let cleanup = || -> Result<()> {
            if delete_video_file {
                if let Some(path) = video {
                    let path = PathBuf::from(path);
                    remove_media_file(&path, &["mp4"])?;
                    remove_media_file(&path.with_extension("bookmarks.json"), &["json"])?;
                }
                if let Some(path) = snapshot {
                    remove_media_file(Path::new(&path), &["jpg", "jpeg", "png"])?;
                }
            }
            Ok(())
        };
        Ok(if cleanup().is_err() {
            "cleanup_failed"
        } else {
            "deleted"
        })
    }

    pub fn delete(&self, id: &str) -> Result<bool> {
        self.delete_match(id, false)
    }

    pub fn has_video_path(&self, path: &str) -> Result<bool> {
        self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM matches WHERE video_path=?1)",
            [path],
            |row| row.get(0),
        )
    }

    pub fn list(&self, filter: Filter) -> Result<Vec<Match>> {
        self.list_for_account(filter, None)
    }

    pub fn list_for_account(
        &self,
        filter: Filter,
        account_name: Option<&str>,
    ) -> Result<Vec<Match>> {
        self.0
            .prepare(&format!(
                "{MATCH_SELECT} WHERE (?1 IS NULL OR map_name=?1)
                 AND (?2 IS NULL OR legend=?2) AND (?3 IS NULL OR mode=?3)
                 AND (?4 IS NULL OR TRIM(COALESCE(account_name,''))=?4) ORDER BY started_at DESC,id"
            ))?
            .query_map(
                params![
                    filter.map_name,
                    filter.legend,
                    filter.mode,
                    account_name.map(str::trim)
                ],
                decode_match,
            )?
            .collect()
    }

    pub fn list_summaries_for_account(
        &self,
        filter: Filter,
        account_name: Option<&str>,
    ) -> Result<Vec<MatchListRow>> {
        let base = MATCH_SELECT
            .strip_suffix(" FROM matches")
            .unwrap_or(MATCH_SELECT);
        let sql = format!(
            "{base}, s.match_id, s.placement, s.kills, s.assists, s.participations,
                s.damage, s.survival_secs, s.rp_delta, s.rank_tier, s.rank_points, s.knocks,
                (SELECT COUNT(*) FROM combat_events e WHERE e.match_id=matches.id
                    AND e.counted=1 AND e.kind='death'),
                (SELECT json_group_array(json_object(
                    'player_name',player_name,'legend',legend,
                    'is_local',json(CASE WHEN is_local THEN 'true' ELSE 'false' END),
                    'kills',kills,'assists',assists,'knocks',knocks,'damage',damage,
                    'survival_time_s',survival_time_s) ORDER BY slot)
                 FROM match_squad_members WHERE match_id=matches.id)
             FROM matches LEFT JOIN match_stats s ON s.match_id=matches.id
             WHERE (?1 IS NULL OR matches.map_name=?1)
                AND (?2 IS NULL OR matches.legend=?2) AND (?3 IS NULL OR matches.mode=?3)
                AND (?4 IS NULL OR TRIM(COALESCE(matches.account_name,''))=?4)
             ORDER BY matches.started_at DESC,matches.id"
        );
        self.0
            .prepare(&sql)?
            .query_map(
                params![
                    filter.map_name,
                    filter.legend,
                    filter.mode,
                    account_name.map(str::trim)
                ],
                |row| {
                    let game = decode_match(row)?;
                    let stats = row
                        .get::<_, Option<String>>(22)?
                        .map(|_| -> Result<Stats> {
                            let stats = Stats {
                                placement: row.get(23)?,
                                kills: row.get(24)?,
                                assists: row.get(25)?,
                                participations: row.get(26)?,
                                damage: row.get(27)?,
                                survival_secs: row.get(28)?,
                                rp_delta: row.get(29)?,
                                rank_tier: row.get(30)?,
                                rank_points: row.get(31)?,
                                knocks: row.get(32)?,
                            };
                            Ok(if game.rank_table_version == "legacy_v1" {
                                stats
                            } else {
                                stats.sanitized(&game.manual_locks)
                            })
                        })
                        .transpose()?;
                    let squad_members =
                        serde_json::from_str(&row.get::<_, String>(34)?).map_err(|e| {
                            rusqlite::Error::FromSqlConversionFailure(
                                34,
                                rusqlite::types::Type::Text,
                                Box::new(e),
                            )
                        })?;
                    Ok(MatchListRow {
                        squad_members,
                        game,
                        stats,
                        deaths: row.get::<_, i64>(33)? as usize,
                    })
                },
            )?
            .collect()
    }

    pub fn list_accounts(&self) -> Result<Vec<AccountSummary>> {
        self.0
            .prepare(
                "SELECT TRIM(COALESCE(m.account_name,'')), COUNT(*), MAX(m.started_at),
                    (SELECT s.rank_tier FROM matches lm
                     LEFT JOIN match_stats s ON s.match_id=lm.id
                     WHERE TRIM(COALESCE(lm.account_name,''))=TRIM(COALESCE(m.account_name,''))
                     AND LOWER(lm.mode)='ranked'
                     ORDER BY lm.started_at DESC,lm.id DESC LIMIT 1),
                    (SELECT s.rank_points FROM matches lm
                     LEFT JOIN match_stats s ON s.match_id=lm.id
                     WHERE TRIM(COALESCE(lm.account_name,''))=TRIM(COALESCE(m.account_name,''))
                     AND LOWER(lm.mode)='ranked'
                     ORDER BY lm.started_at DESC,lm.id DESC LIMIT 1)
                 FROM matches m GROUP BY TRIM(COALESCE(m.account_name,''))
                 ORDER BY MAX(m.started_at) DESC,TRIM(COALESCE(m.account_name,''))",
            )?
            .query_map([], |row| {
                Ok(AccountSummary {
                    account_name: row.get(0)?,
                    match_count: row.get(1)?,
                    latest_started_at: row.get(2)?,
                    latest_rank_tier: row.get(3)?,
                    latest_rank_points: row.get(4)?,
                })
            })?
            .collect()
    }

    pub fn delete_account(&self, account_name: &str) -> Result<u64> {
        let tx = self.0.unchecked_transaction()?;
        let account_name = account_name.trim();
        hwapex::forget_account(&tx, account_name)?;
        for table in ["combat_events", "track_points", "ring_zones", "match_stats"] {
            tx.execute(
                &format!(
                    "DELETE FROM {table} WHERE match_id IN (SELECT id FROM matches WHERE TRIM(COALESCE(account_name,''))=?1)"
                ),
                [account_name],
            )?;
        }
        let deleted = tx.execute(
            "DELETE FROM matches WHERE TRIM(COALESCE(account_name,''))=?1",
            [account_name],
        )?;
        tx.execute(
            "DELETE FROM lobby_rp_history WHERE account_name=?1",
            [account_name],
        )?;
        tx.commit()?;
        Ok(deleted as u64)
    }

    pub fn rename_account(&self, old_name: &str, new_name: &str) -> Result<u64> {
        let new_name = new_name.trim();
        if new_name.is_empty() {
            return Err(rusqlite::Error::InvalidParameterName(
                "new account name cannot be empty".into(),
            ));
        }
        let tx = self.0.unchecked_transaction()?;
        if old_name.trim() == new_name {
            return Ok(0);
        }
        hwapex::forget_account(&tx, old_name.trim())?;
        let renamed = tx.execute(
            "UPDATE matches SET account_name=?2,
                manual_locks=CASE
                    WHEN (','||COALESCE(manual_locks,'')||',') LIKE '%,account_name,%' THEN manual_locks
                    WHEN COALESCE(manual_locks,'')='' THEN 'account_name'
                    ELSE manual_locks||',account_name' END
             WHERE TRIM(COALESCE(account_name,''))=?1",
            params![old_name.trim(), new_name],
        )?;
        tx.execute(
            "UPDATE lobby_rp_history SET account_name=?2 WHERE account_name=?1",
            params![old_name.trim(), new_name],
        )?;
        tx.commit()?;
        Ok(renamed as u64)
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
        let mut combat_events = tx
            .prepare(
                "SELECT id, timestamp_ms, kind, map_x, map_y, confidence, counted, label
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
                    label: row.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        merge_bookmark_events(
            &game,
            &mut combat_events,
            read_sidecar_bookmarks(game.video_path.as_deref())?,
        );
        let track_points = tx
            .prepare(
                "SELECT timestamp_ms, map_x, map_y, confidence, actor, segment_id FROM track_points
             WHERE match_id=? ORDER BY timestamp_ms, actor, segment_id, rowid",
            )?
            .query_map([id], |row| {
                Ok(TrackPoint {
                    timestamp_ms: row.get(0)?,
                    map_x: row.get(1)?,
                    map_y: row.get(2)?,
                    confidence: row.get(3)?,
                    actor: row.get(4)?,
                    segment_id: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        let ring_zones = tx
            .prepare(
                "SELECT round, timestamp_ms, center_x, center_y, radius, kind, confidence, source, closing_started_at_ms, closed_at_ms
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
                    source: row.get(7)?,
                    closing_started_at_ms: row.get(8)?,
                    closed_at_ms: row.get(9)?,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        let squad_members = tx
            .prepare(
                "SELECT player_name,legend,is_local,kills,assists,knocks,damage,survival_time_s
                 FROM match_squad_members WHERE match_id=? ORDER BY slot",
            )?
            .query_map([id], |row| {
                Ok(SquadMember {
                    player_name: row.get(0)?,
                    legend: row.get(1)?,
                    is_local: row.get(2)?,
                    kills: row.get(3)?,
                    assists: row.get(4)?,
                    knocks: row.get(5)?,
                    damage: row.get(6)?,
                    survival_time_s: row.get(7)?,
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
            squad_members,
        }))
    }
    pub fn landing_spots_for_account(
        &self,
        map_name: &str,
        account_name: Option<&str>,
    ) -> Result<Vec<HeatPoint>> {
        self.0
            .prepare(
                "SELECT p.map_x,p.map_y,1 FROM track_points p
                 JOIN matches m ON m.id=p.match_id
                 WHERE m.map_name=?1 AND (?2 IS NULL OR TRIM(COALESCE(m.account_name,''))=?2)
                 AND p.actor='self' AND p.confidence>=0.25
                 AND p.map_x>=40 AND p.map_x<=960 AND p.map_y>=40 AND p.map_y<=960
                 AND p.timestamp_ms=(
                     SELECT min(q.timestamp_ms) FROM track_points q
                     WHERE q.match_id=p.match_id AND q.actor='self' AND q.confidence>=0.25
                     AND q.map_x>=40 AND q.map_x<=960 AND q.map_y>=40 AND q.map_y<=960
                 )",
            )?
            .query_map(params![map_name, account_name.map(str::trim)], |r| {
                Ok(HeatPoint {
                    kind: "drop".into(),
                    map_x: r.get(0)?,
                    map_y: r.get(1)?,
                    count: r.get(2)?,
                })
            })?
            .collect()
    }

    /// Exact coordinate counts per event kind, excluding unlocated and uncounted detections.
    /// Use combat, death and drop as canonical event kinds.
    pub fn heatmap(&self, map_name: &str) -> Result<Vec<HeatPoint>> {
        self.heatmap_for_account(map_name, None)
    }

    pub fn heatmap_for_account(
        &self,
        map_name: &str,
        account_name: Option<&str>,
    ) -> Result<Vec<HeatPoint>> {
        self.0
            .prepare(
                "SELECT kind,map_x,map_y,count(*) FROM combat_events e
                 JOIN matches m ON m.id=e.match_id
                 WHERE m.map_name=?1 AND (?2 IS NULL OR TRIM(COALESCE(m.account_name,''))=?2)
                 AND counted=1 AND map_x IS NOT NULL AND confidence>=0.25
                 AND map_x>=40 AND map_x<=960 AND map_y>=40 AND map_y<=960
                 GROUP BY kind,map_x,map_y ORDER BY kind,map_x,map_y",
            )?
            .query_map(params![map_name, account_name.map(str::trim)], |r| {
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

#[cfg(test)]
mod video_path_tests {
    use super::*;

    #[test]
    fn has_video_path_matches_saved_paths() -> Result<()> {
        let mut store = Store::open(":memory:")?;
        assert!(!store.has_video_path("/videos/match.mp4")?);
        store.save(&Review {
            game: Match {
                id: "match".into(),
                video_path: Some("/videos/match.mp4".into()),
                ..Default::default()
            },
            ..Default::default()
        })?;
        assert!(store.has_video_path("/videos/match.mp4")?);
        assert!(!store.has_video_path("/videos/other.mp4")?);
        Ok(())
    }
}

fn field_locked(locks: &str, field: &str) -> bool {
    locks.split(',').any(|locked| locked == field)
}

fn update_rp_review_note(db: &Connection, id: &str, resolved: bool, add: bool) -> Result<bool> {
    let prior: Option<String> = db
        .query_row("SELECT review_note FROM matches WHERE id=?", [id], |row| {
            row.get(0)
        })
        .optional()?
        .flatten();
    let mut notes: Vec<_> = prior
        .as_deref()
        .unwrap_or("")
        .split('；')
        .filter(|note| !note.is_empty() && !(resolved && *note == "排位分待核对"))
        .collect();
    if add && !notes.contains(&"排位分待核对") {
        notes.push("排位分待核对");
    }
    let note = (!notes.is_empty()).then(|| notes.join("；"));
    Ok(db.execute(
        "UPDATE matches SET needs_review=?2,review_note=?3
         WHERE id=?1 AND (review_note IS NOT ?3 OR needs_review!=?2)",
        params![id, note.is_some(), note],
    )? > 0)
}

fn backfill_unique_lobby_gap(
    db: &Connection,
    account_name: &str,
    rank_tier: &str,
    before_at: i64,
    before_points: i64,
    after_at: i64,
    after_points: i64,
) -> Result<Option<String>> {
    let rows = db
        .prepare(
            "SELECT m.id,s.rp_delta,m.edited,m.rp_source,m.manual_locks,m.mode,m.status,m.capture,s.rank_tier,m.ended_at
             FROM matches m
             LEFT JOIN match_stats s ON s.match_id=m.id
             WHERE TRIM(COALESCE(m.account_name,''))=?1
             AND LOWER(m.mode) NOT IN ('pubs','mixtape','ltm')
             AND m.started_at>?2 AND m.started_at<=?3
             AND (m.ended_at IS NULL OR m.ended_at<=?3)
             ORDER BY m.started_at,m.id",
        )?
        .query_map(params![account_name, before_at, after_at], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, bool>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<i64>>(9)?,
            ))
        })?
        .collect::<Result<Vec<_>>>()?;
    let major = apex_rank::major_floor(rank_tier);
    let mut missing = None;
    let mut known = 0;
    for (id, delta, _edited, source, locks, mode, status, capture, tier, ended_at) in rows {
        if !mode.eq_ignore_ascii_case("ranked")
            || status != "complete"
            || ended_at.is_none()
            || capture != "live"
            || tier
                .as_deref()
                .is_some_and(|tier| apex_rank::major_floor(tier) != major)
        {
            return Ok(None);
        }
        if let Some(delta) = delta {
            if !matches!(
                source.as_str(),
                "verified_ranked_page" | "lobby_diff" | "manual"
            ) && !field_locked(&locks, "rp_delta")
            {
                return Ok(None);
            }
            known += delta;
        } else if source == "verified_ranked_page"
            || ["rank_tier", "rank_points", "rp_delta", "rp_source"]
                .iter()
                .any(|field| field_locked(&locks, field))
            || missing.is_some()
        {
            return Ok(None);
        } else {
            missing = Some(id);
        }
    }
    let Some(id) = missing else { return Ok(None) };
    let delta = after_points - before_points - known;
    if !(-200..=600).contains(&delta) {
        return Ok(None);
    }
    let changed = db.execute(
        "UPDATE match_stats SET rp_delta=?2 WHERE match_id=?1 AND rp_delta IS NULL",
        params![id, delta],
    )? > 0;
    if !changed {
        return Ok(None);
    }
    db.execute(
        "UPDATE matches SET rp_source='lobby_diff' WHERE id=?",
        [&id],
    )?;
    update_rp_review_note(db, &id, true, false)?;
    Ok(Some(id))
}

fn read_stats(db: &Connection, id: &str) -> Result<Option<Stats>> {
    db.query_row(
        "SELECT s.placement, s.kills, s.assists, s.participations, s.damage,
                s.survival_secs, s.rp_delta, s.rank_tier, s.rank_points, s.knocks,
                m.rank_table_version,COALESCE(m.manual_locks,'')
             FROM match_stats s JOIN matches m ON m.id=s.match_id WHERE s.match_id=?",
        [id],
        |row| {
            let stats = Stats {
                placement: row.get(0)?,
                kills: row.get(1)?,
                assists: row.get(2)?,
                participations: row.get(3)?,
                damage: row.get(4)?,
                survival_secs: row.get(5)?,
                rp_delta: row.get(6)?,
                rank_tier: row.get(7)?,
                rank_points: row.get(8)?,
                knocks: row.get(9)?,
            };
            Ok(if row.get::<_, String>(10)? == "legacy_v1" {
                stats
            } else {
                stats.sanitized(&row.get::<_, String>(11)?)
            })
        },
    )
    .optional()
}
