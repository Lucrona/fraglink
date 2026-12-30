-- When this account first signed in to the desktop app. Device tokens are deleted after they
-- are revoked or left idle, so they can't answer "did this person ever have the app?".
ALTER TABLE users ADD COLUMN IF NOT EXISTS app_linked_at timestamptz;

UPDATE users u SET app_linked_at = t.first_at
FROM (SELECT user_id, min(created_at) AS first_at FROM auth_tokens WHERE kind = 'device' GROUP BY user_id) t
WHERE u.id = t.user_id AND u.app_linked_at IS NULL;
