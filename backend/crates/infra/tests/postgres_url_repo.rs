use chrono::{Duration, Utc};
use rust_gon_core::auth::{AuthRepository, UrlCursor};
use rust_gon_core::base62;
use rust_gon_core::domain::{RepoError, UrlRepository};
use rust_gon_core::id_obfuscator::IdObfuscator;
use rust_gon_infra::postgres::PostgresUrlRepository;
use rust_gon_infra::postgres_auth::PostgresAuthRepository;
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

const TEST_SHORT_CODE_SECRET: &str = "test-postgres-short-code-secret";

fn test_obfuscator() -> IdObfuscator {
    IdObfuscator::from_secret(TEST_SHORT_CODE_SECRET).expect("test secret must be valid")
}

async fn setup_repo() -> PostgresUrlRepository {
    let database_url =
        std::env::var("DATABASE_URL").expect("DATABASE_URL must be set for integration tests");
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await
        .expect("failed to connect to PostgreSQL");

    let repo = PostgresUrlRepository::new(pool, test_obfuscator());
    repo.run_migrations()
        .await
        .expect("failed to run migrations");
    repo
}

#[tokio::test]
async fn create_with_generated_code_and_find_active() {
    let repo = setup_repo().await;
    let long_url = "https://example.com/generated-link";

    let created = repo
        .create_with_generated_code(long_url, None, None)
        .await
        .expect("create_with_generated_code should succeed");

    assert_eq!(created.short_code.len(), base62::MIN_CODE_LENGTH);
    assert!(!created.short_code.starts_with("000000"));
    assert!(base62::decode(&created.short_code).is_ok());
    assert_eq!(created.long_url, long_url);

    let found = repo
        .find_active_by_code(&created.short_code, Utc::now())
        .await
        .expect("find_active_by_code should succeed");

    assert_eq!(found, Some(created));
}

#[tokio::test]
async fn create_with_alias_rejects_duplicate() {
    let repo = setup_repo().await;
    let alias = format!("alias-{}", Uuid::new_v4().simple());

    let first = repo
        .create_with_alias(&alias, "https://example.com/first", None, None)
        .await
        .expect("first insert should succeed");
    assert_eq!(first.short_code, alias);

    let second = repo
        .create_with_alias(&alias, "https://example.com/second", None, None)
        .await;
    assert!(matches!(second, Err(RepoError::AliasAlreadyExists)));
}

#[tokio::test]
async fn find_active_by_code_returns_none_when_expired() {
    let repo = setup_repo().await;
    let alias = format!("exp-{}", Uuid::new_v4().simple());
    let now = Utc::now();

    repo.create_with_alias(
        &alias,
        "https://example.com/expired",
        Some(now - Duration::seconds(5)),
        None,
    )
    .await
    .expect("insert expired link should succeed");

    let found = repo
        .find_active_by_code(&alias, now)
        .await
        .expect("query should succeed");
    assert!(found.is_none());
}

#[tokio::test]
async fn generated_code_retries_on_custom_alias_collision() {
    let repo = setup_repo().await;

    // Read the current sequence value and pre-reserve a custom alias matching the next generated code.
    let current_id: i64 = sqlx::query_scalar("SELECT nextval('url_id_seq')")
        .fetch_one(repo.pool())
        .await
        .expect("nextval should succeed");
    let obfuscated = test_obfuscator()
        .obfuscate((current_id + 1) as u64)
        .expect("obfuscate next id should succeed");
    let expected_next_code = base62::encode(obfuscated);

    repo.create_with_alias(
        &expected_next_code,
        "https://example.com/reserved",
        None,
        None,
    )
    .await
    .expect("reserve next code as alias should succeed");

    let created = repo
        .create_with_generated_code("https://example.com/after-collision", None, None)
        .await
        .expect("should retry and succeed with another code");

    assert_ne!(created.short_code, expected_next_code);
}

#[tokio::test]
async fn list_by_user_cursor_pagination_and_owner_scoped_delete() {
    let repo = setup_repo().await;
    let auth_repo = PostgresAuthRepository::new(repo.pool().clone());
    let owner = auth_repo
        .create_user(&format!("own-{}@example.com", Uuid::new_v4().simple()), "h")
        .await
        .unwrap();
    let other = auth_repo
        .create_user(&format!("oth-{}@example.com", Uuid::new_v4().simple()), "h")
        .await
        .unwrap();

    let mut codes = Vec::new();
    for i in 0..3 {
        let rec = repo
            .create_with_generated_code(&format!("https://example.com/p/{i}"), None, Some(owner.id))
            .await
            .unwrap();
        codes.push(rec.short_code);
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }

    let page1 = repo.list_by_user(owner.id, 2, None).await.unwrap();
    assert_eq!(page1.len(), 2);

    let cursor = UrlCursor {
        created_at: page1[1].created_at,
        short_code: page1[1].short_code.clone(),
    };
    let page2 = repo.list_by_user(owner.id, 2, Some(&cursor)).await.unwrap();
    assert_eq!(page2.len(), 1);
    assert_ne!(page2[0].short_code, page1[0].short_code);
    assert_ne!(page2[0].short_code, page1[1].short_code);

    // Other user cannot delete owner's link.
    assert!(!repo.delete_by_user(&codes[0], other.id).await.unwrap());
    // Owner can delete.
    assert!(repo.delete_by_user(&codes[0], owner.id).await.unwrap());
    assert!(repo
        .find_active_by_code(&codes[0], Utc::now())
        .await
        .unwrap()
        .is_none());
}
