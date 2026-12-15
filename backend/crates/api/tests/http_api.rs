use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use rust_gon_api::{build_router, AppState, CreateUrlResponse};
use rust_gon_infra::postgres::PostgresUrlRepository;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;
use uuid::Uuid;

async fn setup_app() -> axum::Router {
    let database_url =
        std::env::var("DATABASE_URL").expect("DATABASE_URL must be set for HTTP integration tests");
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await
        .expect("connect postgres");

    let repo = PostgresUrlRepository::new(pool);
    repo.run_migrations().await.expect("run migrations");

    build_router(AppState {
        repo: Arc::new(repo),
        public_base_url: "http://localhost:80".into(),
    })
}

#[tokio::test]
async fn post_urls_and_get_redirect_302() {
    let app = setup_app().await;

    let req = Request::builder()
        .method("POST")
        .uri("/urls")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"long_url":"https://example.com/hello"}"#))
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);

    let body = res.into_body().collect().await.unwrap().to_bytes();
    let created: CreateUrlResponse = serde_json::from_slice(&body).unwrap();
    let code = created
        .short_url
        .strip_prefix("http://localhost:80/")
        .expect("short_url must start with public base url");

    let redirect_req = Request::builder()
        .method("GET")
        .uri(format!("/{code}"))
        .body(Body::empty())
        .unwrap();

    let redirect_res = app.oneshot(redirect_req).await.unwrap();
    assert_eq!(redirect_res.status(), StatusCode::FOUND);
    assert_eq!(
        redirect_res.headers().get(header::LOCATION).unwrap(),
        "https://example.com/hello"
    );
}

#[tokio::test]
async fn post_urls_rejects_ssrf_with_400() {
    let app = setup_app().await;

    let req = Request::builder()
        .method("POST")
        .uri("/urls")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            r#"{"long_url":"http://169.254.169.254/latest/meta-data/"}"#,
        ))
        .unwrap();

    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn post_urls_duplicate_alias_returns_409() {
    let app = setup_app().await;
    let alias = format!("dup-{}", Uuid::new_v4().simple());
    let payload = format!(r#"{{"long_url":"https://example.com/a","alias":"{alias}"}}"#);

    let first = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(payload.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::CREATED);

    let second = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/urls")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn get_unknown_code_returns_404() {
    let app = setup_app().await;
    let code = format!("missing-{}", Uuid::new_v4().simple());

    let res = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/{code}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}
