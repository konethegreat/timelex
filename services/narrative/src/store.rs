// Written by Kone Tshivhinda & Claude
//! The narrative store. Every query runs inside a [`TenantTx`](timelex_db::TenantTx), so Postgres
//! row-level security confines it to one firm.

use time::OffsetDateTime;
use timelex_auth::Principal;
use timelex_db::TenantPool;
use timelex_identity::{TenantId, UserId};
use uuid::Uuid;

use crate::error::StoreError;

/// Who is acting. Built only from a verified internal token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Actor {
    /// The firm.
    pub tenant: TenantId,
    /// The user acting.
    pub user: UserId,
}

impl From<&Principal> for Actor {
    fn from(principal: &Principal) -> Self {
        Self {
            tenant: principal.tenant,
            user: principal.user,
        }
    }
}

const VALID_ACTIVITY_KINDS: &[&str] = &[
    "email_sent",
    "email_received",
    "meeting",
    "call",
    "document_edit",
    "document_view",
    "web_research",
    "desktop_focus",
    "manual_entry",
];

const VALID_TONES: &[&str] = &["formal", "concise", "detailed"];

fn is_valid_key(value: &str) -> bool {
    let len = value.chars().count();
    (1..=64).contains(&len)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// One row of `narrative.templates`.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct NarrativeTemplate {
    pub id: Uuid,
    pub activity_kind: String,
    pub template_key: String,
    pub pattern: String,
    pub active: bool,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// Input for creating a narrative template.
#[derive(Debug, Clone)]
pub struct NewNarrativeTemplate {
    pub activity_kind: String,
    pub template_key: String,
    pub pattern: String,
    pub active: bool,
}

/// One row of `narrative.client_styles`.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ClientStyle {
    pub client_id: String,
    pub tone: String,
    pub max_length: i32,
    pub prohibited_terms: Vec<String>,
    pub prefer_active_voice: bool,
    pub updated_at: OffsetDateTime,
}

/// Input for upserting a per-client style config.
#[derive(Debug, Clone)]
pub struct PutClientStyle {
    pub client_id: String,
    pub tone: String,
    pub max_length: i32,
    pub prohibited_terms: Vec<String>,
    pub prefer_active_voice: bool,
}

/// One row of `narrative.narratives`.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct NarrativeRecord {
    pub id: Uuid,
    pub matter_id: String,
    pub client_id: String,
    pub template_key: String,
    pub rendered_text: String,
    pub cited_event_ids: Vec<String>,
    pub guard_passed: bool,
    pub fallback_used: bool,
    pub created_at: OffsetDateTime,
}

/// Input for recording a generated narrative.
#[derive(Debug, Clone)]
pub struct NewNarrativeRecord {
    pub matter_id: String,
    pub client_id: String,
    pub template_key: String,
    pub rendered_text: String,
    pub cited_event_ids: Vec<String>,
    pub guard_passed: bool,
    pub fallback_used: bool,
}

/// The narrative store.
#[derive(Clone)]
pub struct Store {
    pool: TenantPool,
}

impl Store {
    /// A store over the service's connection pool.
    pub fn new(pool: TenantPool) -> Self {
        Self { pool }
    }

    /// Check the database answers. For `/health`; reads no tenant data.
    pub async fn ping(&self) -> Result<(), StoreError> {
        Ok(self.pool.ping().await?)
    }

    /// List the caller's firm's narrative templates, ordered by template key.
    pub async fn list_templates(&self, actor: Actor) -> Result<Vec<NarrativeTemplate>, StoreError> {
        let mut tx = self.pool.begin(actor.tenant).await?;
        let rows = sqlx::query_as::<_, NarrativeTemplate>(
            "SELECT id, activity_kind, template_key, pattern, active, created_at, updated_at \
             FROM narrative.templates ORDER BY template_key, id",
        )
        .fetch_all(tx.conn())
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    /// Fetch one active narrative template by `template_key` for the caller's firm.
    pub async fn get_active_template_by_key(
        &self,
        actor: Actor,
        template_key: &str,
    ) -> Result<Option<NarrativeTemplate>, StoreError> {
        let template_key = template_key.trim();
        if !is_valid_key(template_key) {
            return Err(StoreError::Invalid(
                "templateKey must be 1 to 64 safe identifier characters",
            ));
        }
        let mut tx = self.pool.begin(actor.tenant).await?;
        let row = sqlx::query_as::<_, NarrativeTemplate>(
            "SELECT id, activity_kind, template_key, pattern, active, created_at, updated_at \
             FROM narrative.templates WHERE template_key = $1 AND active = true",
        )
        .bind(template_key)
        .fetch_optional(tx.conn())
        .await?;
        tx.commit().await?;
        Ok(row)
    }

    /// Create a narrative template for the caller's firm.
    pub async fn create_template(
        &self,
        actor: Actor,
        input: NewNarrativeTemplate,
    ) -> Result<NarrativeTemplate, StoreError> {
        if !VALID_ACTIVITY_KINDS.contains(&input.activity_kind.as_str()) {
            return Err(StoreError::Invalid("unknown activityKind"));
        }
        let template_key = input.template_key.trim();
        if !is_valid_key(template_key) {
            return Err(StoreError::Invalid(
                "templateKey must be 1 to 64 safe identifier characters",
            ));
        }
        let pattern = input.pattern.trim();
        if pattern.is_empty() || pattern.chars().count() > 1000 {
            return Err(StoreError::Invalid("pattern must be 1 to 1000 characters"));
        }
        let now = OffsetDateTime::now_utc();
        let row = NarrativeTemplate {
            id: Uuid::new_v4(),
            activity_kind: input.activity_kind,
            template_key: template_key.to_owned(),
            pattern: pattern.to_owned(),
            active: input.active,
            created_at: now,
            updated_at: now,
        };
        let mut tx = self.pool.begin(actor.tenant).await?;
        sqlx::query(
            "INSERT INTO narrative.templates \
             (tenant_id, id, activity_kind, template_key, pattern, active, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(actor.tenant.as_uuid())
        .bind(row.id)
        .bind(&row.activity_kind)
        .bind(&row.template_key)
        .bind(&row.pattern)
        .bind(row.active)
        .bind(row.created_at)
        .bind(row.updated_at)
        .execute(tx.conn())
        .await?;
        tx.commit().await?;
        Ok(row)
    }

    /// Fetch one per-client style config for the caller's firm.
    pub async fn get_client_style(&self, actor: Actor, client_id: &str) -> Result<ClientStyle, StoreError> {
        let client_id = client_id.trim();
        if !is_valid_key(client_id) {
            return Err(StoreError::Invalid(
                "clientId must be 1 to 64 safe identifier characters",
            ));
        }
        let mut tx = self.pool.begin(actor.tenant).await?;
        let row = sqlx::query_as::<_, ClientStyle>(
            "SELECT client_id, tone, max_length, prohibited_terms, prefer_active_voice, updated_at \
             FROM narrative.client_styles WHERE client_id = $1",
        )
        .bind(client_id)
        .fetch_optional(tx.conn())
        .await?;
        tx.commit().await?;
        row.ok_or(StoreError::NotFound)
    }

    /// Upsert a per-client style config for the caller's firm.
    pub async fn put_client_style(
        &self,
        actor: Actor,
        input: PutClientStyle,
    ) -> Result<ClientStyle, StoreError> {
        let client_id = input.client_id.trim();
        if !is_valid_key(client_id) {
            return Err(StoreError::Invalid(
                "clientId must be 1 to 64 safe identifier characters",
            ));
        }
        if !VALID_TONES.contains(&input.tone.as_str()) {
            return Err(StoreError::Invalid("tone must be formal, concise, or detailed"));
        }
        if !(40..=2000).contains(&input.max_length) {
            return Err(StoreError::Invalid("maxLength must be between 40 and 2000"));
        }
        if input.prohibited_terms.len() > 100 {
            return Err(StoreError::Invalid(
                "prohibitedTerms must contain at most 100 entries",
            ));
        }
        let mut prohibited = Vec::new();
        for term in &input.prohibited_terms {
            let trimmed = term.trim();
            if trimmed.is_empty() || trimmed.chars().count() > 100 {
                return Err(StoreError::Invalid(
                    "each prohibited term must be 1 to 100 characters",
                ));
            }
            prohibited.push(trimmed.to_owned());
        }
        let now = OffsetDateTime::now_utc();
        let row = ClientStyle {
            client_id: client_id.to_owned(),
            tone: input.tone,
            max_length: input.max_length,
            prohibited_terms: prohibited,
            prefer_active_voice: input.prefer_active_voice,
            updated_at: now,
        };
        let mut tx = self.pool.begin(actor.tenant).await?;
        sqlx::query(
            "INSERT INTO narrative.client_styles \
             (tenant_id, client_id, tone, max_length, prohibited_terms, prefer_active_voice, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT (tenant_id, client_id) DO UPDATE SET \
               tone = EXCLUDED.tone, \
               max_length = EXCLUDED.max_length, \
               prohibited_terms = EXCLUDED.prohibited_terms, \
               prefer_active_voice = EXCLUDED.prefer_active_voice, \
               updated_at = EXCLUDED.updated_at",
        )
        .bind(actor.tenant.as_uuid())
        .bind(&row.client_id)
        .bind(&row.tone)
        .bind(row.max_length)
        .bind(&row.prohibited_terms)
        .bind(row.prefer_active_voice)
        .bind(row.updated_at)
        .execute(tx.conn())
        .await?;
        tx.commit().await?;
        Ok(row)
    }

    /// List generated narratives for the caller's firm, newest first.
    pub async fn list_narratives(&self, actor: Actor) -> Result<Vec<NarrativeRecord>, StoreError> {
        let mut tx = self.pool.begin(actor.tenant).await?;
        let rows = sqlx::query_as::<_, NarrativeRecord>(
            "SELECT id, matter_id, client_id, template_key, rendered_text, cited_event_ids, \
                    guard_passed, fallback_used, created_at \
             FROM narrative.narratives ORDER BY created_at DESC, id",
        )
        .fetch_all(tx.conn())
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    /// Persist a generated narrative record for the caller's firm.
    pub async fn create_narrative(
        &self,
        actor: Actor,
        input: NewNarrativeRecord,
    ) -> Result<NarrativeRecord, StoreError> {
        let matter_id = input.matter_id.trim();
        let client_id = input.client_id.trim();
        let template_key = input.template_key.trim();
        if !is_valid_key(matter_id) || !is_valid_key(client_id) || !is_valid_key(template_key) {
            return Err(StoreError::Invalid(
                "matterId, clientId, and templateKey must be 1 to 64 safe identifier characters",
            ));
        }
        let rendered_text = input.rendered_text.trim();
        if rendered_text.is_empty() || rendered_text.chars().count() > 2000 {
            return Err(StoreError::Invalid("renderedText must be 1 to 2000 characters"));
        }
        if input.cited_event_ids.is_empty() {
            return Err(StoreError::Invalid("at least one citedEventId is required"));
        }
        let row = NarrativeRecord {
            id: Uuid::new_v4(),
            matter_id: matter_id.to_owned(),
            client_id: client_id.to_owned(),
            template_key: template_key.to_owned(),
            rendered_text: rendered_text.to_owned(),
            cited_event_ids: input.cited_event_ids,
            guard_passed: input.guard_passed,
            fallback_used: input.fallback_used,
            created_at: OffsetDateTime::now_utc(),
        };
        let mut tx = self.pool.begin(actor.tenant).await?;
        sqlx::query(
            "INSERT INTO narrative.narratives \
             (tenant_id, id, matter_id, client_id, template_key, rendered_text, cited_event_ids, \
              guard_passed, fallback_used, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(actor.tenant.as_uuid())
        .bind(row.id)
        .bind(&row.matter_id)
        .bind(&row.client_id)
        .bind(&row.template_key)
        .bind(&row.rendered_text)
        .bind(&row.cited_event_ids)
        .bind(row.guard_passed)
        .bind(row.fallback_used)
        .bind(row.created_at)
        .execute(tx.conn())
        .await?;
        tx.commit().await?;
        Ok(row)
    }
}
