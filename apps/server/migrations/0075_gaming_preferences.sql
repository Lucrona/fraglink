-- Gaming Preferences on the public profile: genres, usual play times, voice chat
-- and a free-text gaming region. All nullable; empty means "not set".
-- Display falls back to users.country for Region only when gaming_region is empty.

ALTER TABLE users
    ADD COLUMN IF NOT EXISTS favorite_genres text,
    ADD COLUMN IF NOT EXISTS usually_on text,
    ADD COLUMN IF NOT EXISTS voice_chat text,
    ADD COLUMN IF NOT EXISTS gaming_region text;
