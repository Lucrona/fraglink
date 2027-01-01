# AGENTS.md

Fraglink: a Windows tray app (Tauri), a Rust server (`apps/server`, Axum + Postgres via sqlx) and a static website (`apps/site-web`). See `CLAUDE.md` for build and code conventions.

## Lessons

These rules apply to all coding agents.

### Design/UI

- Let approved mocks and the style guide override these general rules, and get approval before changing visible designs.
- Keep the period bevels, borders, fonts and compact sizes of the retro desktop themes (Cobalt, Charcoal, Flat Navy, Flat Grey).
- Group content with 8/16/24px spacing and slightly lighter surfaces instead of borders, keeping spacing tighter inside groups than between them.
- Use one divider per level. Keep remaining lines at about 6–8% white, inset row dividers to start at the text, and use horizontal lines only in tables.
- Use borders to show state (hover, focus, selected). Inputs are the exception: give them a visible outline with at least 3:1 contrast.
- Set line heights on a 4px grid. Make each icon box the same size as the text's line height (e.g. 20px for 14px text), centre the icon in it, align icons to a common key line, and leave an 8px gap between icon and text.
- Rank elements by importance to the main task: left-align text, show one main action, and remove whatever doesn't help.
- Use the existing palette with one accent colour, few type styles, real screenshots, real game art and real data. Avoid decorative gradients, gradient text, glow, glass blur, 3D effects and stacks of identical rounded cards.
- Use one consistent outline icon family instead of emoji, simplify choices, and make click targets easy to reach, with 44px touch targets on phones.
- Provide sensible defaults, autofill and direct chart labels. Hide advanced settings behind "More options", show progress through multi-step setup, and prefer one small tip over a blocking tour.
- Write public copy in short, plain sentence case without hype or vague claims.

### Motion

- Animate only transform, opacity or clip-path. Never animate width, height, top or margins.
- Reveal content on scroll with `clip-path: inset(...)`, keeping media at its final size. Provide a static fallback for browsers without scroll-driven animation.
- Honour `prefers-reduced-motion` with a static fallback.
- Don't hurt LCP: show above-the-fold main content immediately and keep its image preload. Lazy-load only images below the fold.
- Respond in under 400ms by updating the UI at once and rolling back on failure. Hand off from skeletons to content without layout shifts.
- Animate frequent actions less. Open menus from the control that triggered them, dim the background behind pop-ups, and save celebratory effects for rare milestones.
- Always pair visual feedback with readable text or an accessible label, give hold-to-confirm actions a keyboard alternative, and avoid idle animation in the tray app.

### Workflow

- Make the smallest change that fixes the root cause.
- Reproduce hard bugs with a failing test first, then fix them.
- Verify your own work before saying it's done: run the tests and the app, and take website screenshots at 390x844, 1024, 1366, 1440, 1920 and 2560, both signed in and signed out. Check desktop app changes in all four themes.
- Don't copy existing bad patterns. When a mistake repeats, add an automatic check for it.
- Before finishing, run an adversarial self-review covering races, stale caches and invalidation, every account-lock path revoking sessions, and performance on large tables.
- If you stop mid-task, leave a short handoff note in the working tree listing what's done, what's left and which files changed. Don't commit the note.
- Review for business logic, security and edge cases, and read review comments before finishing. Don't install third-party agent add-ons or plugins.
- Avoid N+1 queries, index searched and sorted columns, and cache rarely changing data with correct invalidation.

### Privacy

- Never store account or personal data in localStorage.
- Never put user data into innerHTML; render it as text.
- Never put internal notes, API limits, or PR or mock wording in public UI or changelogs.
- Check permissions and ownership on the server for every request, validate input and uploads, guard one-time actions against repeats, treat user text sent to agents as untrusted, and keep secrets out of browser code, the app and git history.

## Review guidelines

When reviewing a pull request, look for what breaks in production, not what a linter would catch. Skip purely cosmetic style, naming and formatting preferences unless they hide a bug. Do flag violations of the Lessons section above: check new and changed code against every rule there. Approved mocks and the style guide take precedence for UI, and the retro desktop themes keep their period design.

Flag as P1 (must fix before merge):
- Auth and sessions: anything touching sign-in, 2FA, tokens, password reset, account lock, ban or suspend. Every account-lock path must revoke sessions.
- Privacy: presence, hours, games or profile data shown to someone who shouldn't see it (private profiles, hidden games, invisible status, 18+ games, signed-out visitors, non-friends).
- Data deletion or bulk updates: wrong scope, missing `WHERE`, no way back.
- Injection: SQL built from strings, unescaped HTML in the website (XSS), user data rendered through innerHTML, unsafe URLs.
- Account or personal data stored in localStorage, and secrets committed or exposed to the browser or app.
- Payments or anything that costs money.

Flag as P2 (should fix):
- Business logic errors and unhandled edge cases (empty lists, nulls, time zones, midnight and week boundaries, very large values).
- Concurrency and races: double submits, stale reads, two deploys or requests overlapping.
- Stale caches and missing invalidation.
- Performance on large tables: N+1 queries, missing indexes, unbounded queries, polling load.
- Website: layout shift, broken phone view, timers or listeners leaking across page changes, animations ignoring reduced motion.
- Motion: animations of anything other than transform, opacity or clip-path, missing static fallbacks, and changes that delay LCP.
- Design/UI: unnecessary borders or duplicate dividers, input outlines below 3:1 contrast, misaligned or mis-sized icons, and unwanted changes to approved designs or retro desktop themes.
- Workflow: symptom patches, hard bugs fixed without a regression test, copied bad patterns, and missing verification for the affected views.
- Public text: internal notes, API limits, or PR or mock wording in the UI or changelogs.

Public text (UI copy, changelogs) must not contain internal dev notes, API limits or PR wording.
