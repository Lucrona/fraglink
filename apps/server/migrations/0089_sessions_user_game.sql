-- "Your activity" and "Friends who play" read one player's sessions of one game, newest
-- first. The existing keys lead with only the user or only the game.
CREATE INDEX IF NOT EXISTS sessions_user_game
    ON sessions (user_id, game_id, ended_at DESC);
