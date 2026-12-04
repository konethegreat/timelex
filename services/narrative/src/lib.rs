// Written by Kone Tshivhinda & Claude
//! TimeLex narrative service (library first).
//!
//! Scaffolded via `tools/new-service` and aligned with ADR-0031 (P3-09): owns its own
//! service-local Postgres RLS schema (`narrative`), OpenAPI contract (`narrative.v1.yaml`),
//! health/meta endpoints, internal-token authentication, and telemetry.

mod error;
pub mod http;
mod store;

pub use error::StoreError;
pub use store::{
    Actor, ClientStyle, NarrativeRecord, NarrativeTemplate, NewNarrativeRecord, NewNarrativeTemplate,
    PutClientStyle, Store,
};

/// Contract version implemented by this crate.
pub const NARRATIVE_CONTRACT_VERSION: &str = "0.1.0";

/// The narrative schema's migrations, embedded at build time. Run them as `timelex_migrator`
/// with `search_path = narrative` (see `deploy/postgres/README.md`).
pub static MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");
