-- Ideas and tips posted to Fraglink HQ by the team's bots, or added by the owner.
CREATE TABLE hq_suggestions (
    id                bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    bot               text NOT NULL CHECK (bot IN
                        ('chief_of_staff', 'cto', 'head_of_growth', 'executive_assistant', 'owner')),
    title             text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 80),
    -- lower case with single spaces, for spotting the same idea posted twice
    title_key         text NOT NULL,
    why               text NOT NULL CHECK (char_length(why) BETWEEN 1 AND 200),
    area              text CHECK (area IN ('site', 'app', 'growth', 'ops', 'general')),
    status            text NOT NULL DEFAULT 'new' CHECK (status IN ('new', 'yes', 'no', 'later')),
    -- bumped on every status change, so a stale page or Undo can't overwrite a newer decision
    rev               integer NOT NULL DEFAULT 0,
    reply             text CHECK (char_length(reply) BETWEEN 1 AND 300),
    revisit_on        date,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    status_changed_at timestamptz
);
CREATE INDEX hq_suggestions_created ON hq_suggestions (created_at DESC, id DESC);
CREATE INDEX hq_suggestions_status ON hq_suggestions (status, created_at DESC, id DESC);
CREATE INDEX hq_suggestions_updated ON hq_suggestions (updated_at DESC, id DESC);
CREATE INDEX hq_suggestions_dup ON hq_suggestions (bot, title_key);
CREATE INDEX hq_suggestions_rate ON hq_suggestions (bot, created_at);
