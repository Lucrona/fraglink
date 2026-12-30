-- HQ history: aggregate counts and health results only. Nothing here identifies anyone.
-- Grants for the office stats role live in a separate file (the role may not exist).

-- Players online / playing, one row per 5-minute bucket. Kept 90 days.
CREATE TABLE IF NOT EXISTS hq_activity_samples (
    bucket  timestamptz PRIMARY KEY,
    online  integer NOT NULL,
    playing integer NOT NULL
);

-- Service checks, one row per service per minute. Kept 8 days (the longest view is 7).
CREATE TABLE IF NOT EXISTS hq_health_samples (
    bucket  timestamptz NOT NULL,
    service text NOT NULL,
    ok      boolean NOT NULL,
    ms      integer,
    PRIMARY KEY (bucket, service)
);

-- Host load for the Server health sparklines, one row per minute. Kept 8 days.
CREATE TABLE IF NOT EXISTS hq_host_samples (
    bucket  timestamptz PRIMARY KEY,
    cpu_pct real,
    mem_pct real
);

-- Current count of active desktop devices per app version ('' = not known). Replaced
-- every few minutes, so the office stats job never needs to read sign-in records.
CREATE TABLE IF NOT EXISTS hq_adoption (
    version    text PRIMARY KEY,
    devices    integer NOT NULL,
    sampled_at timestamptz NOT NULL
);

-- The desktop app's version as last seen on a device sign-in. `user_agent` is only
-- written at sign-in, so it goes stale after an auto-update. Nullable, so older
-- server builds keep working.
ALTER TABLE auth_tokens ADD COLUMN IF NOT EXISTS app_version text;
