-- Staff verification ("blue tick") and 18+ game flags, plus the two player settings
-- for 18+ games. Additive only.
--
-- Flags live in their own table, not on `games` or `game_overrides`: a game on the
-- public list may have no `games` row until somebody plays it, and `game_overrides`
-- rows are replaced as a whole and dropped when empty.
-- `games.verified` is unrelated: it means the game's name may be shown publicly.

CREATE TABLE game_flags (
    game_id        text PRIMARY KEY,
    verified_at    timestamptz,
    verified_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    -- what the server worked out from the Steam store facts and the name
    adult_auto     boolean NOT NULL DEFAULT false,
    -- the staff choice, which wins over `adult_auto`
    adult_override text NOT NULL DEFAULT 'auto' CHECK (adult_override IN ('auto', 'yes', 'no')),
    is_adult       boolean NOT NULL GENERATED ALWAYS AS
        (adult_override = 'yes' OR (adult_override = 'auto' AND adult_auto)) STORED,
    updated_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX game_flags_adult ON game_flags (game_id) WHERE is_adult;

-- Both off until the player turns them on.
ALTER TABLE users ADD COLUMN show_adult_games boolean NOT NULL DEFAULT false;
ALTER TABLE users ADD COLUMN show_adult_publicly boolean NOT NULL DEFAULT false;

-- The games that already carry the tick in the desktop app (games.json and
-- overrides.json), so none of them loses it.
INSERT INTO game_flags (game_id, verified_at)
SELECT id, now() FROM unnest(ARRAY[
    'wow', 'hearthstone', 'marvel_rivals', 'star_citizen', '112_operator', 'steam:793460'
]) AS id;

-- Hide what is already known to be 18+ (Steam content descriptors 3 and 4) from the
-- first request. The server adds name cues and keeps this current from start-up on.
WITH adult AS (
    SELECT game_id, steam_appid FROM game_feed_cache
    WHERE jsonb_typeof(details_json->'content_descriptors'->'ids') = 'array'
      AND (details_json->'content_descriptors'->'ids' @> '[3]'
           OR details_json->'content_descriptors'->'ids' @> '[4]')
)
INSERT INTO game_flags (game_id, adult_auto)
SELECT game_id, true FROM adult
UNION
SELECT g.id, true FROM games g JOIN adult a ON a.steam_appid = g.steam_appid
ON CONFLICT (game_id) DO UPDATE SET adult_auto = true;
