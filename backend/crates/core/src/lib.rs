//! Pure domain logic and traits for the rust-gon URL shortener.
//! Has no infrastructure dependencies (DB, Redis, RabbitMQ, HTTP).

pub mod analytics;
pub mod auth;
pub mod base62;
pub mod cache;
pub mod domain;
pub mod id_obfuscator;
pub mod qr;
pub mod rate_limiter;
pub mod service;
pub mod validate_url;
