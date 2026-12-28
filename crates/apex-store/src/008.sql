-- Legacy rows have no reliable provenance. Never assume they were captured live.
ALTER TABLE matches ADD COLUMN capture TEXT NOT NULL DEFAULT 'unknown';
ALTER TABLE matches ADD COLUMN edited INTEGER NOT NULL DEFAULT 0;
UPDATE matches SET capture='demo' WHERE id LIKE 'demo-%';
UPDATE hwapex_rank_outbox SET status='unverified' WHERE status='pending';
PRAGMA user_version=8;
