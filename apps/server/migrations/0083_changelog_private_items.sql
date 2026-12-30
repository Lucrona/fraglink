-- Private changelog log: server, infrastructure, security, deploy and admin/HQ notes. These
-- are admin-only (GET /api/v1/admin/changelog*) and never appear on any public page or API.
-- changelog_entries is untouched: its new_items/changes/fixes stay the public Features,
-- Improvements and Fixes. Additive only; no backfill, rewrite or deletion.
CREATE TABLE changelog_private_items (
    id         bigserial PRIMARY KEY,
    -- NULL once the entry is deleted: the log keeps the note.
    entry_id   bigint REFERENCES changelog_entries(id) ON DELETE SET NULL,
    area       text NOT NULL CHECK (area IN ('App', 'Website')),
    entry_date date NOT NULL,
    version    text CHECK (version IS NULL OR length(version) BETWEEN 1 AND 40),
    category   text NOT NULL CHECK (category IN
        ('server', 'infrastructure', 'security', 'deploy', 'admin', 'uncategorised')),
    body       text NOT NULL CHECK (length(body) BETWEEN 1 AND 1000),
    created_at timestamptz NOT NULL DEFAULT now(),
    created_by uuid REFERENCES users(id) ON DELETE SET NULL
);

CREATE INDEX changelog_private_items_entry ON changelog_private_items (entry_id);
CREATE INDEX changelog_private_items_recent
    ON changelog_private_items (entry_date DESC, id DESC);
