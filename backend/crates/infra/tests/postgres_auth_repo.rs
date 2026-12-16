use chrono::{Duration, Utc};
use rust_gon_core::auth::{generate_api_key, generate_refresh_token, AuthError, AuthRepository};
use rust_gon_core::id_obfuscator::IdObfuscator;
use rust_gon_infra::postgres::PostgresUrlRepository;
use rust_gon_infra::postgres_auth::PostgresAuthRepository;
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

async fn setup_auth_repo() -> PostgresAuthRepository {
    let database_url =
        std::env::var("DATABASE_URL").expect("DATABASE_URL must be set for integration tests");
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await
        .expect("failed to connect to PostgreSQL");

    let url_repo = PostgresUrlRepository::new(
        pool.clone(),
        IdObfuscator::from_secret("test-auth-migrations").unwrap(),
    );
    url_repo
        .run_migrations()
        .await
        .expect("failed to run migrations");

    PostgresAuthRepository::new(pool)
}

#[tokio::test]
async fn create_user_rejects_duplicate_email() {
    let repo = setup_auth_repo().await;
    let email = format!("user-{}@example.com", Uuid::new_v4().simple());

    let created = repo
        .create_user(&email, "$argon2id$v=19$m=19456,t=2,p=1$fake$hash")
        .await
        .expect("first create_user should succeed");
    assert_eq!(created.email, email);

    let dup = repo
        .create_user(&email, "$argon2id$v=19$m=19456,t=2,p=1$fake$hash2")
        .await;
    assert_eq!(dup, Err(AuthError::EmailAlreadyExists));

    let found = repo
        .find_user_by_email(&email)
        .await
        .expect("find_user_by_email should succeed")
        .expect("user should exist");
    assert_eq!(found.user.id, created.id);
}

#[tokio::test]
async fn refresh_token_store_revoke_and_revoke_all() {
    let repo = setup_auth_repo().await;
    let email = format!("rt-{}@example.com", Uuid::new_v4().simple());
    let user = repo.create_user(&email, "hash").await.unwrap();

    let t1 = generate_refresh_token();
    let t2 = generate_refresh_token();
    let exp = Utc::now() + Duration::days(7);

    let id1 = repo
        .store_refresh_token(user.id, &t1.hash, exp)
        .await
        .unwrap();
    let _id2 = repo
        .store_refresh_token(user.id, &t2.hash, exp)
        .await
        .unwrap();

    let rec1 = repo
        .find_refresh_token_by_hash(&t1.hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rec1.id, id1);
    assert!(rec1.revoked_at.is_none());

    repo.revoke_refresh_token(id1).await.unwrap();
    let rec1_after = repo
        .find_refresh_token_by_hash(&t1.hash)
        .await
        .unwrap()
        .unwrap();
    assert!(rec1_after.revoked_at.is_some());

    repo.revoke_all_refresh_tokens_for_user(user.id)
        .await
        .unwrap();
    let rec2_after = repo
        .find_refresh_token_by_hash(&t2.hash)
        .await
        .unwrap()
        .unwrap();
    assert!(rec2_after.revoked_at.is_some());
}

#[tokio::test]
async fn api_key_create_authenticate_list_and_revoke() {
    let repo = setup_auth_repo().await;
    let email = format!("ak-{}@example.com", Uuid::new_v4().simple());
    let user = repo.create_user(&email, "hash").await.unwrap();
    let other_user = repo
        .create_user(
            &format!("other-{}@example.com", Uuid::new_v4().simple()),
            "hash",
        )
        .await
        .unwrap();

    let key = generate_api_key();
    let created = repo
        .create_api_key(user.id, "CLI Token", &key.prefix, &key.hash)
        .await
        .unwrap();
    assert_eq!(created.name, "CLI Token");
    assert_eq!(created.key_prefix, key.prefix);

    let (key_id, auth_user) = repo
        .find_active_user_by_api_key_hash(&key.hash)
        .await
        .unwrap()
        .expect("active API key should authenticate");
    assert_eq!(key_id, created.id);
    assert_eq!(auth_user.id, user.id);

    let listed = repo.list_api_keys_for_user(user.id).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, created.id);

    // Other user cannot revoke.
    assert!(!repo
        .revoke_api_key(created.id, other_user.id)
        .await
        .unwrap());

    // Owner revokes -> no longer authenticates or lists.
    assert!(repo.revoke_api_key(created.id, user.id).await.unwrap());
    assert!(repo
        .find_active_user_by_api_key_hash(&key.hash)
        .await
        .unwrap()
        .is_none());
    assert!(repo
        .list_api_keys_for_user(user.id)
        .await
        .unwrap()
        .is_empty());
}
