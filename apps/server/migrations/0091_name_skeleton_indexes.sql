-- Finding a lookalike name, and the rows whose skeletons still need working out (the
-- second pair of indexes is nearly empty once they are). Reads carry on while these build.
CREATE INDEX IF NOT EXISTS users_name_skeletons
    ON users USING gin (name_skeletons);
CREATE INDEX IF NOT EXISTS users_name_skeletons_stale
    ON users (id)
    WHERE name_skeletons_src IS DISTINCT FROM '2' || chr(10) || handle || chr(10) || display_name;
CREATE INDEX IF NOT EXISTS handle_redirects_name_skeletons
    ON handle_redirects USING gin (name_skeletons);
CREATE INDEX IF NOT EXISTS handle_redirects_name_skeletons_stale
    ON handle_redirects (old_handle)
    WHERE name_skeletons_src IS DISTINCT FROM '2' || chr(10) || old_handle;
