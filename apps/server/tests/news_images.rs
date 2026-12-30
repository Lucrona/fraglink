//! News pictures: the uploaded PNG keeps its URL and bytes, and the smaller WebP copy has a
//! URL of its own, so a cache that ignores `Vary` can't mix the two.
mod common;
use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;

#[sqlx::test(migrator = "fraglink_server::MIGRATOR")]
async fn png_and_webp_have_separate_urls(pool: PgPool) {
    let dir = std::env::temp_dir().join(format!("fraglink-news-img-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("news-img")).unwrap();
    let img = image::RgbaImage::from_fn(200, 120, |x, y| image::Rgba([x as u8, y as u8, 90, 255]));
    img.save(dir.join("news-img/abc123.png")).unwrap();
    let st = state_with(pool, |c| c.data_dir = dir.clone());
    let app = fraglink_server::router(st);

    for (path, kind) in [
        ("/api/v1/news-img/abc123.png", "image/png"),
        ("/api/v1/news-img/abc123.png.webp", "image/webp"),
        // the PNG is unchanged after the copy was made
        ("/api/v1/news-img/abc123.png", "image/png"),
    ] {
        let r = api(&app, "GET", path, None, None).await;
        assert_eq!(r.status, StatusCode::OK, "{path}");
        assert_eq!(r.headers["content-type"], kind, "{path}");
        assert!(
            r.headers.get("vary").is_none_or(|v| v != "Accept"),
            "{path}"
        );
    }
    for path in [
        "/api/v1/news-img/missing.png.webp",
        "/api/v1/news-img/abc123.png.webp.webp",
        "/api/v1/news-img/..%2Fabc123.png.webp",
    ] {
        let r = api(&app, "GET", path, None, None).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{path}");
    }
    let _ = std::fs::remove_dir_all(dir);
}
