-- Lookalike "skeletons" of usernames, nicknames and old usernames, so a new nickname
-- can't pass for someone else's (see src/name_safety.rs). The server works them out:
-- it fills existing rows after starting, and compares unfilled rows itself until then.
--
-- Nullable columns without a default: no table rewrite, only a brief lock. The indexes
-- are in the next migration so this lock is not held while they build.
ALTER TABLE users
    ADD COLUMN IF NOT EXISTS name_skeletons text[],
    ADD COLUMN IF NOT EXISTS name_skeletons_src text;
ALTER TABLE handle_redirects
    ADD COLUMN IF NOT EXISTS name_skeletons text[],
    ADD COLUMN IF NOT EXISTS name_skeletons_src text;
