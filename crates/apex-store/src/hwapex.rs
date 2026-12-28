use super::{Match, Stats, Store, read_stats};
use rusqlite::{Connection, OptionalExtension, Result, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HwapexBinding {
    pub origin: String,
    pub user_id: String,
    pub local_account_name: String,
    pub remote_account_id: String,
    pub remote_account_name: String,
    pub sync_rank: bool,
    pub is_primary: bool,
    pub is_published: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HwapexOutboxJob {
    pub local_match_id: String,
    pub origin: String,
    pub user_id: String,
    pub remote_account_id: String,
    pub client_match_uuid: String,
    pub revision: i64,
    pub payload_json: String,
    pub payload_digest: String,
    pub status: String,
    pub attempts: i64,
    pub next_retry_at: i64,
    pub last_error: Option<String>,
    pub synced_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HwapexOutboxSummary {
    pub pending_count: u64,
    pub last_synced_at: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Serialize)]
struct RankPayload<'a> {
    started_at: String,
    observed_at: String,
    rank_tier: &'a str,
    division: Option<i64>,
    rank_points: Option<i64>,
    rp_delta: Option<i64>,
    revision: i64,
    capture: &'a str,
    edited: bool,
    needs_review: bool,
}

type Listener = Arc<dyn Fn() + Send + Sync>;
static LISTENERS: OnceLock<Mutex<HashMap<PathBuf, Listener>>> = OnceLock::new();

pub fn register_hwapex_outbox_listener(path: impl AsRef<Path>, listener: Listener) {
    LISTENERS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .insert(path.as_ref().to_path_buf(), listener);
}

fn notify(path: &Path) {
    let listener = LISTENERS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .get(path)
        .cloned();
    if let Some(listener) = listener {
        listener();
    }
}

pub(crate) fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn timestamp(ms: i64) -> String {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into())
}

fn division(rank_tier: &str) -> Option<i64> {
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

fn payload(game: &Match, stats: &Stats, revision: i64) -> (String, String) {
    let rank_tier = stats.rank_tier.as_deref().unwrap_or_default().trim();
    let mut value = serde_json::to_value(RankPayload {
        started_at: timestamp(game.started_at),
        observed_at: timestamp(game.ended_at.unwrap_or(game.started_at)),
        rank_tier,
        division: division(rank_tier),
        rank_points: stats.rank_points,
        rp_delta: stats.rp_delta,
        revision,
        capture: &game.capture,
        edited: game.edited,
        needs_review: game.needs_review,
    })
    .unwrap();
    value.as_object_mut().unwrap().remove("revision");
    let canonical = serde_json::to_vec(&value).unwrap();
    value.as_object_mut().unwrap().insert(
        "revision".into(),
        serde_json::Value::Number(revision.into()),
    );
    (
        serde_json::to_string(&value).unwrap(),
        format!("{:x}", Sha256::digest(&canonical)),
    )
}

pub(super) fn cancel_pending(tx: &Connection, id: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM hwapex_rank_outbox WHERE local_match_id=? AND status!='synced'",
        [id],
    )?;
    Ok(())
}

pub(super) fn forget_account(tx: &Connection, name: &str) -> Result<()> {
    tx.execute(
        "DELETE FROM hwapex_rank_outbox WHERE status!='synced' AND local_match_id IN
        (SELECT id FROM matches WHERE TRIM(account_name)=?)",
        [name],
    )?;
    tx.execute(
        "DELETE FROM hwapex_bindings WHERE local_account_name=?",
        [name],
    )?;
    Ok(())
}

fn eligible(game: &Match, stats: Option<&Stats>) -> bool {
    game.capture == "live"
        && !game.edited
        && !game.id.starts_with("demo-")
        && game.status == "complete"
        && game.mode.eq_ignore_ascii_case("ranked")
        && !game.account_name.trim().is_empty()
        && !game.needs_review
        && stats.is_some_and(|stats| {
            stats
                .rank_tier
                .as_deref()
                .is_some_and(|tier| !tier.trim().is_empty())
                || stats.rank_points.is_some()
        })
}

pub(crate) fn enqueue_for_match(tx: &Connection, id: &str) -> Result<bool> {
    let Some(game) = tx
        .query_row(
            &format!("{} WHERE id=?", super::MATCH_SELECT),
            [id],
            super::decode_match,
        )
        .optional()?
    else {
        cancel_pending(tx, id)?;
        return Ok(false);
    };
    let stats = read_stats(tx, id)?;
    if !eligible(&game, stats.as_ref()) {
        cancel_pending(tx, id)?;
        return Ok(false);
    }
    let stats = stats.unwrap();
    let account_name = game.account_name.trim();
    let Some((origin, user_id, remote_account_id)) = tx
        .query_row(
            "SELECT origin,user_id,remote_account_id FROM hwapex_bindings
             WHERE local_account_name=? AND sync_rank=1 LIMIT 1",
            [account_name],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?
    else {
        cancel_pending(tx, id)?;
        return Ok(false);
    };
    let existing = tx
        .query_row(
            "SELECT revision,payload_digest,origin,user_id,remote_account_id FROM hwapex_rank_outbox WHERE local_match_id=?",
            [id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_,String>(2)?,row.get::<_,String>(3)?,row.get::<_,String>(4)?)),
        )
        .optional()?;
    let revision = if let Some((revision, ..)) = existing.as_ref() {
        revision + 1
    } else {
        tx.query_row(
            "SELECT COALESCE(MAX(revision),0)+1 FROM hwapex_rank_outbox
             WHERE origin=? AND user_id=? AND remote_account_id=?",
            params![origin, user_id, remote_account_id],
            |row| row.get(0),
        )?
    };
    let (payload_json, digest) = payload(&game, &stats, revision);
    if existing.as_ref().is_some_and(|(_, previous, o, u, r)| {
        previous == &digest && (o, u, r) == (&origin, &user_id, &remote_account_id)
    }) {
        return Ok(false);
    }
    let client_match_uuid = Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!("apex-replay:{origin}:{user_id}:{id}").as_bytes(),
    );
    if existing.is_none() {
        tx.execute(
            "INSERT INTO hwapex_rank_outbox
                (local_match_id,origin,user_id,remote_account_id,client_match_uuid,revision,payload_json,payload_digest)
             VALUES (?,?,?,?,?,?,?,?)",
            params![id, origin, user_id, remote_account_id, client_match_uuid.to_string(), revision, payload_json, digest],
        )?;
    } else {
        tx.execute(
            "UPDATE hwapex_rank_outbox SET client_match_uuid=?,origin=?,user_id=?,remote_account_id=?,revision=?,
                payload_json=?,payload_digest=?,status='pending',attempts=0,next_retry_at=0,
                last_error=NULL,synced_at=NULL WHERE local_match_id=?",
            params![
                client_match_uuid.to_string(),origin,
                user_id,
                remote_account_id,
                revision,
                payload_json,
                digest,
                id
            ],
        )?;
    }
    Ok(true)
}

impl Store {
    pub(crate) fn outbox_path(&self) -> &Path {
        self.0
            .path()
            .map(Path::new)
            .unwrap_or(Path::new(":memory:"))
    }

    pub fn upsert_hwapex_binding(&mut self, binding: &HwapexBinding) -> Result<()> {
        let tx = self.0.transaction()?;
        // One local account has one current sync destination. A stale
        // credential from another login must not win the enqueue lookup.
        tx.execute(
            "UPDATE hwapex_bindings SET sync_rank=0 WHERE local_account_name=? AND (origin!=? OR user_id!=?)",
            params![binding.local_account_name.trim(),binding.origin,binding.user_id],
        )?;
        tx.execute(
            "INSERT INTO hwapex_bindings
                (origin,user_id,local_account_name,remote_account_id,remote_account_name,sync_rank,is_primary,is_published,updated_at)
             VALUES (?,?,?,?,?,?,?,?,?)
             ON CONFLICT(origin,user_id,local_account_name) DO UPDATE SET
                remote_account_id=excluded.remote_account_id,remote_account_name=excluded.remote_account_name,
                sync_rank=excluded.sync_rank,is_primary=excluded.is_primary,
                is_published=excluded.is_published,updated_at=excluded.updated_at",
            params![
                binding.origin,
                binding.user_id,
                binding.local_account_name.trim(),
                binding.remote_account_id,
                binding.remote_account_name,
                binding.sync_rank,
                binding.is_primary,
                binding.is_published,
                now_unix_ms(),
            ],
        )?;
        tx.execute(
            "DELETE FROM hwapex_rank_outbox WHERE status!='synced'
            AND local_match_id IN (SELECT id FROM matches WHERE TRIM(account_name)=?3)
            AND (origin!=?1 OR user_id!=?2 OR remote_account_id!=?4 OR ?5=0)",
            params![
                binding.origin,
                binding.user_id,
                binding.local_account_name.trim(),
                binding.remote_account_id,
                binding.sync_rank
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn hwapex_bindings(&self, origin: &str, user_id: &str) -> Result<Vec<HwapexBinding>> {
        self.0
            .prepare(
                "SELECT origin,user_id,local_account_name,remote_account_id,remote_account_name,
                    sync_rank,is_primary,is_published,updated_at FROM hwapex_bindings
                 WHERE origin=? AND user_id=? ORDER BY local_account_name",
            )?
            .query_map(params![origin, user_id], |row| {
                Ok(HwapexBinding {
                    origin: row.get(0)?,
                    user_id: row.get(1)?,
                    local_account_name: row.get(2)?,
                    remote_account_id: row.get(3)?,
                    remote_account_name: row.get(4)?,
                    sync_rank: row.get(5)?,
                    is_primary: row.get(6)?,
                    is_published: row.get(7)?,
                    updated_at: row.get(8)?,
                })
            })?
            .collect()
    }

    pub fn clear_hwapex_session(&self, origin: &str, user_id: &str) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM hwapex_rank_outbox WHERE origin=? AND user_id=? AND status!='synced'",
            params![origin, user_id],
        )?;
        tx.execute(
            "DELETE FROM hwapex_bindings WHERE origin=? AND user_id=?",
            params![origin, user_id],
        )?;
        tx.commit()
    }

    pub fn hwapex_outbox_summary(
        &self,
        origin: &str,
        user_id: &str,
    ) -> Result<HwapexOutboxSummary> {
        self.0.query_row(
            "SELECT (SELECT COUNT(*) FROM hwapex_rank_outbox WHERE origin=?1 AND user_id=?2 AND status='pending'),
                (SELECT MAX(synced_at) FROM hwapex_rank_outbox WHERE origin=?1 AND user_id=?2),
                (SELECT last_error FROM hwapex_rank_outbox WHERE origin=?1 AND user_id=?2 AND last_error IS NOT NULL
                    ORDER BY rowid DESC LIMIT 1)",
            params![origin, user_id],
            |row| {
                Ok(HwapexOutboxSummary {
                    pending_count: row.get::<_, i64>(0)? as u64,
                    last_synced_at: row.get(1)?,
                    last_error: row.get(2)?,
                })
            },
        )
    }

    pub fn next_hwapex_outbox_job(
        &self,
        origin: &str,
        user_id: &str,
        now: i64,
    ) -> Result<Option<HwapexOutboxJob>> {
        self.0
            .query_row(
                "SELECT local_match_id,origin,user_id,remote_account_id,client_match_uuid,revision,
                    payload_json,payload_digest,status,attempts,next_retry_at,last_error,synced_at
                 FROM hwapex_rank_outbox AS q WHERE origin=? AND user_id=? AND status='pending' AND next_retry_at<=?
                 AND EXISTS (SELECT 1 FROM matches m JOIN match_stats s ON s.match_id=m.id
                    JOIN hwapex_bindings b ON b.local_account_name=TRIM(m.account_name)
                    WHERE m.id=q.local_match_id AND m.capture='live' AND NOT m.edited AND NOT m.needs_review
                    AND m.status='complete' AND LOWER(m.mode)='ranked'
                    AND (s.rank_points IS NOT NULL OR LENGTH(TRIM(s.rank_tier))>0)
                    AND b.origin=q.origin AND b.user_id=q.user_id AND b.remote_account_id=q.remote_account_id AND b.sync_rank=1)
                 ORDER BY next_retry_at,rowid LIMIT 1",
                params![origin, user_id, now],
                |row| {
                    Ok(HwapexOutboxJob {
                        local_match_id: row.get(0)?,
                        origin: row.get(1)?,
                        user_id: row.get(2)?,
                        remote_account_id: row.get(3)?,
                        client_match_uuid: row.get(4)?,
                        revision: row.get(5)?,
                        payload_json: row.get(6)?,
                        payload_digest: row.get(7)?,
                        status: row.get(8)?,
                        attempts: row.get(9)?,
                        next_retry_at: row.get(10)?,
                        last_error: row.get(11)?,
                        synced_at: row.get(12)?,
                    })
                },
            )
            .optional()
    }

    pub fn mark_hwapex_synced(&self, job: &HwapexOutboxJob, now: i64) -> Result<bool> {
        Ok(self.0.execute(
            "UPDATE hwapex_rank_outbox SET status='synced',last_error=NULL,synced_at=?,next_retry_at=0
             WHERE local_match_id=? AND origin=? AND user_id=? AND remote_account_id=? AND revision=? AND payload_digest=? AND status='pending'",
            params![now, job.local_match_id,job.origin,job.user_id,job.remote_account_id,job.revision, job.payload_digest],
        )? > 0)
    }

    pub fn retry_hwapex_job(
        &self,
        job: &HwapexOutboxJob,
        error: &str,
        next_retry_at: i64,
    ) -> Result<()> {
        self.0.execute(
            "UPDATE hwapex_rank_outbox SET attempts=attempts+1,next_retry_at=?,last_error=?
             WHERE local_match_id=? AND origin=? AND user_id=? AND remote_account_id=? AND revision=? AND payload_digest=? AND status='pending'",
            params![next_retry_at, error, job.local_match_id,job.origin,job.user_id,job.remote_account_id,job.revision, job.payload_digest],
        )?;
        Ok(())
    }

    pub fn reconcile_hwapex_job(&self, job: &HwapexOutboxJob, current_revision: i64) -> Result<()> {
        let mut payload: serde_json::Value = serde_json::from_str(&job.payload_json).unwrap();
        payload["revision"] = serde_json::Value::Number((current_revision + 1).into());
        self.0.execute(
            "UPDATE hwapex_rank_outbox SET revision=?,payload_json=?,attempts=attempts+1,next_retry_at=0,
                last_error=? WHERE local_match_id=? AND origin=? AND user_id=? AND remote_account_id=? AND revision=? AND payload_digest=? AND status='pending'",
            params![
                current_revision + 1,
                serde_json::to_string(&payload).unwrap(),
                format!("已按云端 revision {} 重新排队", current_revision),
                job.local_match_id,job.origin,job.user_id,job.remote_account_id,job.revision,
                job.payload_digest,
            ],
        )?;
        Ok(())
    }

    pub fn quarantine_hwapex_job(&self, job: &HwapexOutboxJob, error: &str) -> Result<()> {
        self.0.execute(
            "UPDATE hwapex_rank_outbox SET status='conflict',last_error=?,attempts=attempts+1
             WHERE local_match_id=? AND origin=? AND user_id=? AND remote_account_id=? AND revision=? AND payload_digest=? AND status='pending'",
            params![error, job.local_match_id,job.origin,job.user_id,job.remote_account_id,job.revision, job.payload_digest],
        )?;
        Ok(())
    }

    pub fn reset_hwapex_retries(&self, origin: &str, user_id: &str) -> Result<()> {
        self.0.execute(
            "UPDATE hwapex_rank_outbox SET next_retry_at=0 WHERE origin=? AND user_id=? AND status='pending'",
            params![origin, user_id],
        )?;
        Ok(())
    }

    pub fn notify_hwapex_outbox(&self) {
        notify(self.outbox_path());
    }
}
