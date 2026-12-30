-- Command-line edits (approve-game / unapprove-game) run in their own process. They
-- take the next value here, and the running server watches it to drop its cached
-- public catalogue.
CREATE SEQUENCE IF NOT EXISTS catalogue_version;
SELECT nextval('catalogue_version');
