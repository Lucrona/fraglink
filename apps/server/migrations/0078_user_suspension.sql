-- Temporary account block. Ban stays permanent (users.banned_at). A suspension
-- with suspended_until in the past is lifted on the next sign-in and by the
-- hourly maintenance job. Additive: the previous binary keeps working.
ALTER TABLE users ADD COLUMN IF NOT EXISTS suspended_at timestamptz;
ALTER TABLE users ADD COLUMN IF NOT EXISTS suspended_until timestamptz;
ALTER TABLE users ADD COLUMN IF NOT EXISTS suspend_reason text
    CHECK (suspend_reason IS NULL OR char_length(suspend_reason) <= 200);
