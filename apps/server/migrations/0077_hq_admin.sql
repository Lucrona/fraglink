-- HQ admin sessions and richer staff audit rows. Additive: the previous binary
-- keeps working. HQ sign-in is owner/admin only and always needs two-step.

CREATE TABLE IF NOT EXISTS hq_sessions (
    id            uuid PRIMARY KEY,
    user_id       uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash    bytea NOT NULL UNIQUE,
    csrf_hash     bytea NOT NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    last_seen_at  timestamptz NOT NULL DEFAULT now(),
    expires_at    timestamptz NOT NULL,
    step_up_until timestamptz,
    revoked_at    timestamptz,
    ip            text,
    user_agent    text
);
CREATE INDEX IF NOT EXISTS hq_sessions_user
    ON hq_sessions (user_id) WHERE revoked_at IS NULL;
CREATE INDEX IF NOT EXISTS hq_sessions_expiry
    ON hq_sessions (expires_at) WHERE revoked_at IS NULL;

-- HQ password step uses the same 5-minute MFA tickets as website sign-in.
ALTER TABLE mfa_tickets DROP CONSTRAINT IF EXISTS mfa_tickets_kind_check;
ALTER TABLE mfa_tickets ADD CONSTRAINT mfa_tickets_kind_check
    CHECK (kind IN ('web', 'device', 'hq'));

ALTER TABLE admin_audit ADD COLUMN IF NOT EXISTS ip text;
ALTER TABLE admin_audit ADD COLUMN IF NOT EXISTS source text;
ALTER TABLE admin_audit ADD COLUMN IF NOT EXISTS user_agent text;
