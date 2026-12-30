//! An artwork fetch across server restarts. A separate test binary from `art_backfill.rs`:
//! these start workers, which would disturb the pick-query counter over there.
mod common;
use common::*;
use fraglink_server::art_backfill::{resume, resume_on_boot, start, status, stop};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;

async fn add_game(pool: &PgPool, id: &str, name: &str, appid: Option<i32>) {
    sqlx::query("INSERT INTO games (id, name, steam_appid, verified) VALUES ($1, $2, $3, true)")
        .bind(id)
        .bind(name)
        .bind(appid)
        .execute(pool)
        .await
        .unwrap();
}

fn empty_sigs() -> fraglink_core::signatures::SignatureDb {
    fraglink_core::signatures::SignatureDb::from_json(r#"{"schema":1,"version":"0","games":[]}"#)
        .unwrap()
}

/// A server process over `pool`: two of them in a row are a restart. The pacing is long
/// (and the boot delay twelve times that), so nothing is fetched while we look.
fn process(pool: &PgPool, data: &std::path::Path, enabled: bool) -> fraglink_server::AppState {
    let data = data.to_path_buf();
    let mut st = state_with(pool.clone(), move |c| {
        c.data_dir = data;
        c.art_backfill = enabled;
        c.art_backfill_every_secs = 30;
    });
    st.sigs = Arc::new(empty_sigs());
    st.games.install_empty();
    st
}

/// `due`: whether its one game is ready to fetch ("-infinity") or not yet ("infinity").
async fn running_job(pool: &PgPool, due: &str) {
    sqlx::query(
        "INSERT INTO art_backfill_run (status, started_by, remaining)
         VALUES ('running', 'old', 1)",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO art_backfill_queue (game_id, state, next_due_at)
         VALUES ('left_over', 'pending', $1::timestamptz)",
    )
    .bind(due)
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_job_running_at_restart_resumes_with_one_worker(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    running_job(&pool, "infinity").await;
    let st = process(&pool, dir.path(), true);
    let before = status(&st).await.unwrap();
    assert_eq!(
        before["worker_alive"], false,
        "AppState::new spawns nothing"
    );

    // the boot resume and staff clicks landing together still give one run, one worker
    tokio::join!(
        resume_on_boot(&st),
        async {
            start(&st, "staff").await.unwrap();
        },
        async {
            resume(&st, "staff").await.unwrap();
        },
    );
    let after = status(&st).await.unwrap();
    assert_eq!(after["status"], "running");
    assert_eq!(after["worker_alive"], true);
    assert_eq!(after["remaining"], 1);
    let runs: i64 = sqlx::query_scalar("SELECT count(*) FROM art_backfill_run")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(runs, 1);
    assert_eq!(stop(&st).await.unwrap()["worker_alive"], false);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_job_staff_stopped_stays_stopped_and_stop_then_resume_carries_on(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    running_job(&pool, "infinity").await;
    let first = process(&pool, dir.path(), true);
    resume_on_boot(&first).await;
    stop(&first).await.unwrap();

    let second = process(&pool, dir.path(), true);
    resume_on_boot(&second).await;
    let s = status(&second).await.unwrap();
    assert_eq!(s["status"], "stopped");
    assert_eq!(s["worker_alive"], false);
    assert_eq!(s["can_resume"], true);

    // stop, then resume: it is running again, so the next restart picks it up
    resume(&second, "staff").await.unwrap();
    let third = process(&pool, dir.path(), true);
    resume_on_boot(&third).await;
    let s = status(&third).await.unwrap();
    assert_eq!(s["status"], "running");
    assert_eq!(s["worker_alive"], true);
    stop(&third).await.unwrap();
    stop(&second).await.unwrap();
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn restart_with_the_feature_off_does_nothing(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    running_job(&pool, "infinity").await;
    let st = process(&pool, dir.path(), false);
    resume_on_boot(&st).await;
    let s = status(&st).await.unwrap();
    assert_eq!(s["status"], "running");
    assert_eq!(s["worker_alive"], false);
}

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn a_resumed_job_fetches_and_finishes(pool: PgPool) {
    let dir = tempfile::tempdir().unwrap();
    add_game(&pool, "left_over", "Left Over", None).await;
    running_job(&pool, "-infinity").await;
    let data = dir.path().to_path_buf();
    let mut st = state_with(pool.clone(), move |c| {
        c.data_dir = data;
        c.art_backfill = true;
        c.art_backfill_every_secs = 0;
    });
    st.sigs = Arc::new(empty_sigs());
    st.games.install_empty();
    resume_on_boot(&st).await;
    for _ in 0..200 {
        let s = status(&st).await.unwrap();
        if s["status"] == "finished" {
            assert_eq!(s["done"], 1, "{s}");
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the resumed job never finished");
}
