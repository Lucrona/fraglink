-- Public Games page listing: automatic hide for adult/junk titles, plus a
-- per-game staff override. Additive only: default is 'auto', no rows are
-- rewritten, and sessions / hours / player tables are untouched.
--
-- This is separate from game_overrides.hidden, which also shows the player as
-- "Playing a game". Catalogue listing only affects the public /games list,
-- search, and Games tab tiles. Profiles and hours stay as they are.

ALTER TABLE game_overrides
    ADD COLUMN IF NOT EXISTS catalogue_listing text NOT NULL DEFAULT 'auto';

ALTER TABLE game_overrides
    DROP CONSTRAINT IF EXISTS game_overrides_catalogue_listing_check;

ALTER TABLE game_overrides
    ADD CONSTRAINT game_overrides_catalogue_listing_check
    CHECK (catalogue_listing IN ('auto', 'hide', 'show'));
