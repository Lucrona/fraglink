-- Read-only HQ Wall sessions ("Remember this display for 30 days"). Additive: the
-- previous binary keeps working. A separate table from hq_sessions, so nothing
-- that accepts a staff session can ever pick one of these up.

CREATE TABLE IF NOT EXISTS hq_wall_sessions (
    id           uuid PRIMARY KEY,
    user_id      uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash   bytea NOT NULL UNIQUE,
    csrf_hash    bytea NOT NULL,
    label        text,
    created_at   timestamptz NOT NULL DEFAULT now(),
    last_seen_at timestamptz NOT NULL DEFAULT now(),
    -- fixed at sign-in (created + 30 days), never extended
    expires_at   timestamptz NOT NULL,
    revoked_at   timestamptz,
    ip           text,
    user_agent   text
);
CREATE INDEX IF NOT EXISTS hq_wall_sessions_user
    ON hq_wall_sessions (user_id);
CREATE INDEX IF NOT EXISTS hq_wall_sessions_expiry
    ON hq_wall_sessions (expires_at);
