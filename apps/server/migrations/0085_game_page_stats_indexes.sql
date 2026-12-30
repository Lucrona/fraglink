-- Game pages total one game across all players (the display_min rule), so imported and
-- Steam hours need to be found by game. The existing keys lead with user_id.
CREATE INDEX IF NOT EXISTS hours_entries_imported_game
    ON hours_entries (game_id)
    WHERE tier = 'imported';
CREATE INDEX IF NOT EXISTS steam_playtime_game
    ON steam_playtime (game_id);
