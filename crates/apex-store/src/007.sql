CREATE TABLE IF NOT EXISTS hwapex_bindings (
    origin TEXT NOT NULL,
    user_id TEXT NOT NULL,
    local_account_name TEXT NOT NULL,
    remote_account_id TEXT NOT NULL,
    remote_account_name TEXT NOT NULL,
    sync_rank INTEGER NOT NULL DEFAULT 1,
    is_primary INTEGER NOT NULL DEFAULT 0,
    is_published INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY(origin, user_id, local_account_name)
);
CREATE TABLE IF NOT EXISTS hwapex_rank_outbox (
    local_match_id TEXT PRIMARY KEY,
    origin TEXT NOT NULL,
    user_id TEXT NOT NULL,
    remote_account_id TEXT NOT NULL,
    client_match_uuid TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1,
    payload_json TEXT NOT NULL,
    payload_digest TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    attempts INTEGER NOT NULL DEFAULT 0,
    next_retry_at INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    synced_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_hwapex_rank_outbox_due
    ON hwapex_rank_outbox(origin, user_id, status, next_retry_at);
CREATE INDEX IF NOT EXISTS idx_hwapex_rank_outbox_account
    ON hwapex_rank_outbox(origin, user_id, remote_account_id, revision);
PRAGMA user_version = 7;
