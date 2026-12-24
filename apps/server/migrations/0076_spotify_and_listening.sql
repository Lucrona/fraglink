-- Spotify profile link (no OAuth) and live listening status from the desktop app.
ALTER TABLE users ADD COLUMN IF NOT EXISTS spotify_url text;
ALTER TABLE users ADD COLUMN IF NOT EXISTS show_spotify_status boolean NOT NULL DEFAULT true;

ALTER TABLE presence ADD COLUMN IF NOT EXISTS listening_track text;
ALTER TABLE presence ADD COLUMN IF NOT EXISTS listening_artist text;
ALTER TABLE presence ADD COLUMN IF NOT EXISTS listening_source text;
