-- One-time insert of changelog rows that lived only in the static changelog.html
-- (24 Nov, 4 Nov, 2 Nov, and October App/Website notes). Idempotent on
-- (area, entry_date, version). Mid-November and 29–30 Nov rows are already live.
-- Run only after a verified /var/backups/fraglink/ deploy backup. Do not touch other tables.
BEGIN;

INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$App$cl$, DATE $cl$2026-10-12$cl$, $cl$0.3.0-beta.1$cl$,
       ARRAY[$cl$- The first beta$cl$,$cl$- Nicknames: pick the name friends see, keep your @username$cl$,$cl$- Profiles with your games, hours and a profile picture, plus a refreshed website$cl$,$cl$- Link Steam, Battle.net and Discord from the app or the website$cl$,$cl$- Same privacy switches in the app and on the website$cl$,$cl$- Announcements show as a slim banner$cl$]::text[], ARRAY[$cl$- Bigger pop-ups when friends come online or start a game$cl$,$cl$- Groups show who's online$cl$]::text[], '{}'::text[],
       $cl$2026-10-12 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$App$cl$
    AND e.entry_date = DATE $cl$2026-10-12$cl$
    AND e.version IS NOT DISTINCT FROM $cl$0.3.0-beta.1$cl$
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$App$cl$, DATE $cl$2026-10-19$cl$, $cl$0.3.0-beta.2$cl$,
       ARRAY[$cl$- Date of birth at sign-up, 13 or older only$cl$,$cl$- Friend request count on the Friends tab$cl$,$cl$- Friend requests can reach you by email$cl$,$cl$- Website friends lists update live$cl$]::text[], ARRAY[$cl$- Under-18 accounts start private$cl$,$cl$- Age hidden by default$cl$,$cl$- Hours are either Tracked or Imported, estimated hours gone$cl$]::text[], '{}'::text[],
       $cl$2026-10-19 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$App$cl$
    AND e.entry_date = DATE $cl$2026-10-19$cl$
    AND e.version IS NOT DISTINCT FROM $cl$0.3.0-beta.2$cl$
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$App$cl$, DATE $cl$2026-10-19$cl$, $cl$0.3.0-beta.3$cl$,
       ARRAY[$cl$- Show connected account names privacy switch$cl$,$cl$- Send friend requests from private profiles$cl$]::text[], ARRAY[$cl$- Leaderboards count imported hours the same way your profile does$cl$,$cl$- Every column in a profile's Games table sorts$cl$,$cl$- App always connects to playfraglink.com, no server field to fill in$cl$,$cl$- Manual hour imports turned off, Steam import unchanged$cl$]::text[], ARRAY[$cl$- Game icons missing on public profiles for visitors$cl$,$cl$- Password resets not saying clearly when they worked$cl$]::text[],
       $cl$2026-10-19 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$App$cl$
    AND e.entry_date = DATE $cl$2026-10-19$cl$
    AND e.version IS NOT DISTINCT FROM $cl$0.3.0-beta.3$cl$
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$App$cl$, DATE $cl$2026-10-25$cl$, $cl$0.3.0-beta.4$cl$,
       ARRAY[$cl$- Crash log$cl$]::text[], '{}'::text[], ARRAY[$cl$- Freeze when the Steam library was rescanned during a game$cl$,$cl$- App locking up after errors$cl$,$cl$- Game showing twice or "switching" to itself$cl$,$cl$- Games sharing an exe name getting mixed up$cl$]::text[],
       $cl$2026-10-25 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$App$cl$
    AND e.entry_date = DATE $cl$2026-10-25$cl$
    AND e.version IS NOT DISTINCT FROM $cl$0.3.0-beta.4$cl$
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$App$cl$, DATE $cl$2026-10-25$cl$, $cl$0.3.0-beta.5$cl$,
       ARRAY[$cl$- "Playing X? Add it!" prompt for unknown programs, added games get reviewed so they get their proper name$cl$,$cl$- Remove games you added yourself in Options › Games, your hours stay$cl$]::text[], '{}'::text[], ARRAY[$cl$- Wrong World of Warcraft detect path$cl$,$cl$- Duplicate store copies of a game$cl$]::text[],
       $cl$2026-10-25 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$App$cl$
    AND e.entry_date = DATE $cl$2026-10-25$cl$
    AND e.version IS NOT DISTINCT FROM $cl$0.3.0-beta.5$cl$
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$Website$cl$, DATE $cl$2026-10-26$cl$, NULL,
       ARRAY[$cl$- WoW character popup with gear, raid progress, PvP, collections and professions$cl$,$cl$- Show guild switch for each character$cl$,$cl$- Top 3 WoW characters on profiles, Show all for the rest$cl$,$cl$- Battle.net page in Settings › Connections to verify WoW characters and upload /played with the addon$cl$,$cl$- Hide one or all characters, with search and paging$cl$,$cl$- Character portraits, class and spec icons$cl$,$cl$- News cover images and an optional button at the end of a post$cl$,$cl$- FAQ, Changelog, Contact, Status and Media pages$cl$,$cl$- BETA stamp and a "You are here" trail on every page$cl$,$cl$- Quick poll$cl$]::text[], ARRAY[$cl$- Refreshed home page with app screenshots$cl$]::text[], '{}'::text[],
       $cl$2026-10-26 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$Website$cl$
    AND e.entry_date = DATE $cl$2026-10-26$cl$
    AND e.version IS NOT DISTINCT FROM NULL
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$App$cl$, DATE $cl$2026-10-26$cl$, $cl$0.3.0-beta.6$cl$,
       ARRAY[$cl$- Detected, not added list in Options › Games, with Add it! and Not a game$cl$,$cl$- Blue tick on games whose detection Fraglink has checked$cl$,$cl$- Tray icon follows your Windows light or dark taskbar$cl$]::text[], ARRAY[$cl$- The name you give a game you added shows for everyone, not just you$cl$,$cl$- Options › Games lists only games installed on this PC, with "Not seeing your game? Add it!" at the top$cl$,$cl$- Clearer startup options$cl$]::text[], ARRAY[$cl$- Windows opening larger than your screen$cl$]::text[],
       $cl$2026-10-26 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$App$cl$
    AND e.entry_date = DATE $cl$2026-10-26$cl$
    AND e.version IS NOT DISTINCT FROM $cl$0.3.0-beta.6$cl$
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$App$cl$, DATE $cl$2026-10-26$cl$, $cl$0.3.0-beta.7$cl$,
       '{}'::text[], ARRAY[$cl$- Bolder tray icon, easier to spot$cl$]::text[], ARRAY[$cl$- Tooltips cut off at the window edges$cl$]::text[],
       $cl$2026-10-26 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$App$cl$
    AND e.entry_date = DATE $cl$2026-10-26$cl$
    AND e.version IS NOT DISTINCT FROM $cl$0.3.0-beta.7$cl$
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$Website$cl$, DATE $cl$2026-10-27$cl$, NULL,
       ARRAY[$cl$- Feature your top 3 WoW characters under Manage WoW (searchable, separate for Retail and Forever)$cl$,$cl$- Welcome email after confirming your address, with tips for getting started$cl$,$cl$- Wowhead tooltips on WoW gear slots (item level, enchants, gems)$cl$,$cl$- Wowhead links anywhere on the site show tooltips$cl$,$cl$- Tap a gear row on phones to open its tooltip, tap again to close$cl$,$cl$- Real Steam, Discord and Battle.net logos in Settings › Connections$cl$,$cl$- Battle.net in Settings › Connections shows when your /played was last imported$cl$]::text[], ARRAY[$cl$- Hours you play after a WoW /played or Steam import add on top of it, importing again replaces the starting point$cl$,$cl$- Steam hours only update when you press Import hours in Settings › Connections$cl$,$cl$- A lower /played upload never lowers your hours, deleted characters keep theirs$cl$,$cl$- WoW menu and loading screen time the app tracked stays on top of your /played total$cl$,$cl$- Upload page no longer offers a WoW recount, contact support if your total looks off$cl$,$cl$- WoW characters matched by Battle.net id: renames and realm transfers count once, sold characters count for the new owner$cl$,$cl$- Hidden WoW characters are hidden on your own profile too$cl$,$cl$- Forever /played uploads closed until it launches, the app tracks Forever hours till then$cl$,$cl$- Welcome email's /played link goes to the Battle.net page$cl$,$cl$- Clearer FAQ and help on linking Battle.net or Discord, /played imports, and imported vs tracked hours$cl$,$cl$- Tooltips follow your mouse and flip near the edge of the screen$cl$,$cl$- Bigger character render in the popup, bottom right of the header$cl$]::text[], '{}'::text[],
       $cl$2026-10-27 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$Website$cl$
    AND e.entry_date = DATE $cl$2026-10-27$cl$
    AND e.version IS NOT DISTINCT FROM NULL
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$App$cl$, DATE $cl$2026-10-27$cl$, $cl$0.3.0-beta.8$cl$,
       ARRAY[$cl$- Flat Navy and Flat Grey themes$cl$,$cl$- Pop-ups redone in Fraglink navy$cl$,$cl$- Accept and Ignore on friend request pop-ups$cl$,$cl$- Update ready pop-up when a new version is downloaded$cl$,$cl$- Tray icon corner mark for your status: green online or Looking to Play, yellow away, hollow ring invisible, greyed out offline$cl$,$cl$- Red tray dot while friend requests are waiting, green download arrow when an update's ready$cl$,$cl$- Tray tooltip shows "N friend requests"$cl$,$cl$- "This session" row in the side panel$cl$,$cl$- Real Steam, Discord and Battle.net logos$cl$,$cl$- Battle.net shows when your /played was last imported, and Steam shows its line too$cl$,$cl$- Note when your Steam game details were private$cl$,$cl$- "Get the Fraglink addon" button (CurseForge)$cl$,$cl$- Reminder to log in to each WoW character once so the addon saves its /played$cl$,$cl$- What's New notice after updating$cl$,$cl$- Help menu with FAQ, Changelog and Contact Us$cl$]::text[], ARRAY[$cl$- Crimson, Emerald and Graphite themes removed, anyone using one moves to Cobalt$cl$,$cl$- Title bar gone from every tab, in all themes$cl$,$cl$- Flat themes have draggable Name / Status column dividers that turn blue on hover$cl$,$cl$- Text sizes are Small, Normal, Large and Larger (Normal is the old Large, settings carry over)$cl$,$cl$- "Playing for" clock removed from the side panel$cl$,$cl$- Red Friends badge with white text, waiting requests highlighted$cl$,$cl$- /played is uploaded on the website$cl$,$cl$- Turning on Auto-Login also turns on Save Password$cl$]::text[], ARRAY[$cl$- Unticking Save Password or Auto-Login not sticking$cl$]::text[],
       $cl$2026-10-27 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$App$cl$
    AND e.entry_date = DATE $cl$2026-10-27$cl$
    AND e.version IS NOT DISTINCT FROM $cl$0.3.0-beta.8$cl$
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$App$cl$, DATE $cl$2026-10-27$cl$, $cl$0.3.0-beta.9$cl$,
       ARRAY[$cl$- Manage WoW button, opens your Battle.net page on the website$cl$]::text[], ARRAY[$cl$- Flat Navy and Flat Grey side panel loses the blue banner and solid blue section bars$cl$,$cl$- Quieter side panel section headers$cl$,$cl$- Friend's avatar sits half above the top of the side panel$cl$,$cl$- Verify WoW characters moved into the World of Warcraft button row$cl$,$cl$- Spotify "coming soon" row hidden for now$cl$]::text[], ARRAY[$cl$- Offline friends showing as green$cl$,$cl$- Status arrow not opening the status menu in the flat themes$cl$]::text[],
       $cl$2026-10-27 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$App$cl$
    AND e.entry_date = DATE $cl$2026-10-27$cl$
    AND e.version IS NOT DISTINCT FROM $cl$0.3.0-beta.9$cl$
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$App$cl$, DATE $cl$2026-10-27$cl$, $cl$0.3.0-beta.9.1$cl$,
       '{}'::text[], ARRAY[$cl$- Pop-up boxes fit the window, even at its smallest size$cl$,$cl$- Change Nickname fits, Save is blue and on the right$cl$,$cl$- Add Friend buttons are blue$cl$,$cl$- Resize grip sits in the true bottom-right corner$cl$]::text[], ARRAY[$cl$- Extra button inside Set Custom Status and Add Custom Group$cl$,$cl$- Resize grip tooltip covering the side panel$cl$]::text[],
       $cl$2026-10-27 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$App$cl$
    AND e.entry_date = DATE $cl$2026-10-27$cl$
    AND e.version IS NOT DISTINCT FROM $cl$0.3.0-beta.9.1$cl$
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$Website$cl$, DATE $cl$2026-11-02$cl$, NULL,
       ARRAY[$cl$- Hours count up live while you play (profile, this week, leaderboards, side panel)$cl$,$cl$- WoW levels update from the armory, no upload needed$cl$,$cl$- Sign-ins pause for 15 min after too many wrong passwords or 2FA codes$cl$]::text[], ARRAY[$cl$- Trending shows games and hours only, no player counts$cl$,$cl$- Newest members box removed from the home page$cl$,$cl$- Site is https only and blocks scripts it didn't ship$cl$]::text[], ARRAY[$cl$- Crashed WoW sessions counted twice$cl$,$cl$- Live updates getting stuck$cl$,$cl$- Database errors not getting logged$cl$]::text[],
       $cl$2026-11-02 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$Website$cl$
    AND e.entry_date = DATE $cl$2026-11-02$cl$
    AND e.version IS NOT DISTINCT FROM NULL
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$App$cl$, DATE $cl$2026-11-02$cl$, $cl$0.3.0-beta.10$cl$,
       ARRAY[$cl$- Real friend pics in the friends list and side panel (Flat Navy, Flat Grey)$cl$,$cl$- Avatar toggle in Options > Appearance (on by default)$cl$,$cl$- My Profile button opens your profile on the website$cl$,$cl$- Detect Games uses the server game list, no app update needed for new games$cl$]::text[], ARRAY[$cl$- Folder hints from the game list now used for every game, not just WoW$cl$,$cl$- This session shows real time in game, "Playing for" clock removed$cl$,$cl$- https only, with a "can't connect, retrying" message$cl$]::text[], ARRAY[$cl$- Red box instead of a friend's avatar$cl$,$cl$- This session stuck on 0m$cl$,$cl$- Rare crashes$cl$,$cl$- Apostrophes in names showing wrong$cl$]::text[],
       $cl$2026-11-02 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$App$cl$
    AND e.entry_date = DATE $cl$2026-11-02$cl$
    AND e.version IS NOT DISTINCT FROM $cl$0.3.0-beta.10$cl$
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$App$cl$, DATE $cl$2026-11-02$cl$, $cl$0.3.0-beta.10.1$cl$,
       ARRAY[$cl$- Icon next to name in Options > Appearance: Game icon or Avatar (replaces the avatar toggle)$cl$,$cl$- Redone What's new pop-up$cl$]::text[], ARRAY[$cl$- Smaller game icon next to names in Flat Navy and Flat Grey$cl$,$cl$- Flat title bars stand out a bit more$cl$,$cl$- Side panel open: the right edge resizes the panel, in every skin$cl$]::text[], ARRAY[$cl$- Friend pics now match the website exactly$cl$,$cl$- Side panel shows the real pic$cl$,$cl$- _ and X off-centre and too big in Options$cl$,$cl$- Resizing grabbed the shadow instead of the window edge$cl$,$cl$- List headers running into each other when the window is narrow$cl$]::text[],
       $cl$2026-11-02 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$App$cl$
    AND e.entry_date = DATE $cl$2026-11-02$cl$
    AND e.version IS NOT DISTINCT FROM $cl$0.3.0-beta.10.1$cl$
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$Website$cl$, DATE $cl$2026-11-04$cl$, NULL,
       ARRAY[$cl$- Time zone setting in Settings: your week and times follow the zone you pick, on every device$cl$,$cl$- New signed-in home with your week at a glance: hours, daily bars, most played and recent games$cl$,$cl$- New signed-out home with an app screenshot carousel$cl$]::text[], ARRAY[$cl$- Weekly hours and the This week leaderboard now count tracked play only. Imported hours stay in your lifetime totals$cl$,$cl$- Home, profile and leaderboards all use the same week, so the numbers always add up$cl$,$cl$- Panel headers match on every page, and Download, FAQ and Settings now have page titles$cl$]::text[], ARRAY[$cl$- Hours this week now always matches the daily bars and game totals$cl$]::text[],
       $cl$2026-11-04 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$Website$cl$
    AND e.entry_date = DATE $cl$2026-11-04$cl$
    AND e.version IS NOT DISTINCT FROM NULL
);


INSERT INTO changelog_entries (area, entry_date, version, new_items, changes, fixes, published_at, content_format)
SELECT $cl$Website$cl$, DATE $cl$2026-11-24$cl$, NULL,
       ARRAY[$cl$- Admin: Fetch all missing button for game art$cl$]::text[], '{}'::text[], ARRAY[$cl$- Admin missing artwork now fetches the same banners as /games, retries past a previous miss, and drops a game from the list once art is found$cl$]::text[],
       $cl$2026-11-24 12:00:00+11$cl$::timestamptz, 'markdown'
WHERE NOT EXISTS (
  SELECT 1 FROM changelog_entries e
  WHERE e.area = $cl$Website$cl$
    AND e.entry_date = DATE $cl$2026-11-24$cl$
    AND e.version IS NOT DISTINCT FROM NULL
);

DO $$
DECLARE n int;
BEGIN
  SELECT count(*) INTO n FROM changelog_entries WHERE published_at IS NOT NULL;
  RAISE NOTICE 'published changelog_entries: %', n;
END $$;
COMMIT;

