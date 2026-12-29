-- Maintenance lifts expired suspensions with
--   suspended_at IS NOT NULL AND suspended_until <= now()
-- Token checks already treat an expired suspended_until as not suspended, so
-- this index is only for the hourly cleanup, not for every authenticated request.
CREATE INDEX IF NOT EXISTS users_suspended_until
    ON users (suspended_until)
    WHERE suspended_at IS NOT NULL;
