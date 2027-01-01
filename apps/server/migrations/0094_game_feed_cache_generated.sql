-- The few `details_json` keys that whole-table reads need, kept beside the blob
-- so those reads never decompress it. Generated, so every write keeps them current.
-- Adding stored columns rewrites the table under an ACCESS EXCLUSIVE lock.
ALTER TABLE game_feed_cache
    ADD COLUMN IF NOT EXISTS store_type text
        GENERATED ALWAYS AS (details_json->>'type') STORED,
    ADD COLUMN IF NOT EXISTS store_name text
        GENERATED ALWAYS AS (details_json->>'name') STORED,
    ADD COLUMN IF NOT EXISTS store_descriptor_ids jsonb
        GENERATED ALWAYS AS (details_json->'content_descriptors'->'ids') STORED,
    ADD COLUMN IF NOT EXISTS payload_kind text
        GENERATED ALWAYS AS (details_json->>'kind') STORED,
    ADD COLUMN IF NOT EXISTS payload_wiki_rev jsonb
        GENERATED ALWAYS AS (details_json->'wiki_rev') STORED;

CREATE INDEX IF NOT EXISTS game_feed_cache_steam_appid_idx
    ON game_feed_cache (steam_appid)
    WHERE steam_appid IS NOT NULL;
