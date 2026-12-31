use fraglink_server::{router, AppState, Config, MIGRATOR};
use sqlx::postgres::PgPoolOptions;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        return admin(&args).await;
    }
    let cfg = Config::from_env()?;
    let db = PgPoolOptions::new()
        .max_connections(10)
        // Fail fast (503 + Retry-After) instead of queueing requests for 30 s.
        .acquire_timeout(std::time::Duration::from_secs(5))
        .connect(&cfg.database_url)
        .await?;
    MIGRATOR.run(&db).await?;
    if cfg.steam_api_key.is_none() {
        tracing::warn!("STEAM_API_KEY is not set: Steam import is disabled (linking still works)");
    }
    let bind = cfg.bind.clone();
    tracing::info!(
        "fraglink-server listening on http://{bind} (public URL {})",
        cfg.public_url
    );
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    let state = AppState::new(db, cfg);
    fraglink_server::presence::reset_all(&state)
        .await
        .map_err(|e| anyhow::anyhow!(e.message))?;
    tokio::spawn(fraglink_server::games::refresh_loop(state.clone()));
    tokio::spawn(fraglink_server::game_history::watch_external_edits(
        state.clone(),
    ));
    // An artwork fetch that was running when the last process stopped carries on.
    fraglink_server::art_backfill::resume_on_boot(&state).await;
    // Lookalike skeletons for names saved before they were stored.
    let names_db = state.db.clone();
    tokio::spawn(async move {
        match fraglink_server::name_safety::backfill(&names_db).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(rows = n, "filled in name skeletons"),
            Err(e) => tracing::warn!(error = ?e, "could not fill in name skeletons"),
        }
    });
    tokio::spawn(fraglink_server::account::purge_loop(state.clone()));
    tokio::spawn(fraglink_server::alerts::run(state.clone()));
    tokio::spawn(fraglink_server::hq_history::run(state.clone()));
    tokio::spawn(fraglink_server::wow::backfill_ids(state.clone()));
    tokio::spawn(fraglink_server::game_flags::refresh_loop(state.clone()));
    tokio::spawn(fraglink_server::game_warm::warm_loop(state.clone()));
    // WoW realm lists: on the back burner (dev.18), not fetched.
    // tokio::spawn(fraglink_server::realms::refresh_loop(state.clone()));
    // Steam hours are imported by hand only (Oct 2026): imports are one-off, and play the app
    // tracks afterwards adds on top (see migration 0045). No scheduled Steam refresh.
    // The peer address decides whether forwarding headers are believed (see `hardening`).
    let app = router(state).into_make_service_with_connect_info::<std::net::SocketAddr>();
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

/// Admin commands (run with the server's environment, e.g. on the VPS):
///   fraglink-server suggestions             list "Track this as a game?" answers
///   fraglink-server approve-game <exe> <name>   publish a program under a name
///   fraglink-server unapprove-game <exe>        show it as "Playing a game" again
///   fraglink-server game-status <id> [--lifecycle live|beta|test|early_access|ended]
///       [--ends|--launches|--date YYYY-MM-DD|none] [--note TEXT] [--by NAME]
///       update a game's status and stamp "last checked" (default by "Fraglink check");
///       with no options it prints the current status
///   fraglink-server hq-suggest              add one HQ suggestion, read as JSON on stdin:
///       {"bot","title","why","area"?,"revisit_on"?}
///   fraglink-server hq-suggest-list         the latest 50 suggestions and their answers, as JSON
/// The two `hq-` commands never run migrations: the deployed server does that.
async fn admin(args: &[String]) -> anyhow::Result<()> {
    let url =
        std::env::var("DATABASE_URL").map_err(|_| anyhow::anyhow!("DATABASE_URL is not set"))?;
    let db = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await?;
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["hq-suggest"] => {
            let mut input = String::new();
            std::io::Read::read_to_string(
                &mut std::io::Read::take(std::io::stdin(), 16 * 1024),
                &mut input,
            )?;
            let new: fraglink_server::hq_suggestions::New = serde_json::from_str(&input)?;
            anyhow::ensure!(
                new.bot != fraglink_server::hq_suggestions::OWNER,
                "Only HQ adds the owner's suggestions."
            );
            let (id, created) = fraglink_server::hq_suggestions::add(&db, &new).await?;
            println!("{}", serde_json::json!({ "id": id, "created": created }));
            return Ok(());
        }
        ["hq-suggest-list"] => {
            let filter = fraglink_server::hq_suggestions::Filter {
                per: Some(50),
                ..Default::default()
            };
            let page = fraglink_server::hq_suggestions::page(&db, &filter)
                .await
                .map_err(|e| anyhow::anyhow!(e.message))?;
            println!("{}", page["items"]);
            return Ok(());
        }
        _ => {}
    }
    MIGRATOR.run(&db).await?;
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["suggestions"] => {
            let rows: Vec<(String, String, i32, String, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
                "SELECT exe, name, reports, status, last_at FROM game_suggestions ORDER BY status = 'new' DESC, reports DESC, last_at DESC LIMIT 200",
            )
            .fetch_all(&db)
            .await?;
            for (exe, name, n, status, at) in rows {
                println!("{status:9} {n:4}  {exe:40} {name}  (last {})", at.format("%Y-%m-%d"));
            }
        }
        ["approve-game", exe, name @ ..] if !name.is_empty() => {
            let id = fraglink_server::names::approve(&db, exe, &name.join(" ")).await?;
            println!("approved {id}; shown under this name from now on");
        }
        ["unapprove-game", exe] => {
            let n = fraglink_server::names::unapprove(&db, exe).await?;
            println!("updated {n} game(s)");
        }
        ["game-status", id, opts @ ..] => {
            let id = id.to_string();
            if opts.is_empty() {
                let s = fraglink_server::game_status::get_db(&db, &id)
                    .await
                    .map_err(|e| anyhow::anyhow!(e.message))?;
                println!("{}", s.map(|v| v.to_string()).unwrap_or_else(|| "(no status)".into()));
                return Ok(());
            }
            let mut u = fraglink_server::game_status::Update {
                checked_by: Some("Fraglink check".into()),
                ..Default::default()
            };
            let mut it = opts.iter();
            while let Some(k) = it.next() {
                let v = it
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("{k} needs a value"))?
                    .to_string();
                match *k {
                    "--lifecycle" => u.lifecycle = Some(v),
                    "--ends" | "--launches" | "--date" => u.date = Some(v),
                    "--note" => u.note = Some(v),
                    "--by" => u.checked_by = Some(v),
                    _ => anyhow::bail!("unknown option {k}"),
                }
            }
            let by = u.checked_by.clone().unwrap_or_default();
            let before = fraglink_server::game_status::get_db(&db, &id)
                .await
                .map_err(|e| anyhow::anyhow!(e.message))?;
            let after = fraglink_server::game_status::set(&db, &id, u)
                .await
                .map_err(|e| anyhow::anyhow!(e))?;
            sqlx::query(
                "INSERT INTO admin_audit(actor_handle, action, target, before, after) VALUES($1, 'game.status', $2, $3, $4)",
            )
            .bind(&by)
            .bind(&id)
            .bind(before)
            .bind(&after)
            .execute(&db)
            .await?;
            println!("{id}: {after}");
        }
        _ => anyhow::bail!("usage: fraglink-server [suggestions | approve-game <exe> <name> | unapprove-game <exe> | game-status <id> [--lifecycle L] [--ends YYYY-MM-DD] [--note TEXT] [--by NAME] | hq-suggest | hq-suggest-list]"),
    }
    Ok(())
}
