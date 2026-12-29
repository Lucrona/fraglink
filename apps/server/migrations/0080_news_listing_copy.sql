-- Listing copy for news posts: optional editorial excerpt, and titles stored
-- without the crossed-swords emoji that listings should not show.
ALTER TABLE news_posts
    ADD COLUMN IF NOT EXISTS summary text
    CHECK (summary IS NULL OR char_length(summary) <= 240);

UPDATE news_posts
SET title = btrim(regexp_replace(replace(replace(title, '⚔️', ''), '⚔', ''), '\s+', ' ', 'g')),
    updated_at = now()
WHERE title LIKE '%⚔%';

UPDATE news_posts
SET summary = 'Bring your World of Warcraft playtime into Fraglink with the /played addon.',
    updated_at = now()
WHERE slug = 'bring-your-wow-hours-into-fraglink'
  AND (summary IS NULL OR summary = '');
