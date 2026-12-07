// Written by Kone Tshivhinda & Claude
//! TimeLex narrative service (library first).
//!
//! Scaffolded via `tools/new-service` and aligned with ADR-0031 (P3-09): owns its own
//! service-local Postgres RLS schema (`narrative`), OpenAPI contract (`narrative.v1.yaml`),
//! deterministic narrative templates, per-client style config, and strict number guard.

mod error;
pub mod guard;
pub mod http;
mod store;
pub mod style;
pub mod templates;

pub use error::StoreError;
pub use guard::{check_number_guard, GuardEvidence, GuardReport};
pub use store::{
    Actor, ClientStyle, NarrativeRecord, NarrativeTemplate, NewNarrativeRecord, NewNarrativeTemplate,
    PutClientStyle, Store,
};
pub use style::{apply_style_constraints, check_style, ClientStyleConfig, StyleReport, Tone};
pub use templates::{
    generate_narrative, render_deterministic_narrative, ActivityKind, GeneratedNarrative, NarrativeInput,
};

/// Contract version implemented by this crate.
pub const NARRATIVE_CONTRACT_VERSION: &str = "0.1.0";

/// The narrative schema's migrations, embedded at build time. Run them as `timelex_migrator`
/// with `search_path = narrative` (see `deploy/postgres/README.md`).
pub static MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");
