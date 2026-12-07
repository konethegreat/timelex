// Written by Kone Tshivhinda & Claude
//! The narrative service's HTTP layer: `contracts/openapi/narrative.v1.yaml`.
//!
//! `/health` and `/v1/meta` are open on the private interface. Every other route demands an
//! internal token signed by the gateway (ADR-0012) and accepts only a tenant principal. Reads
//! need `time:read`; template and style writes need `settings:manage`. The firm and user come
//! from the verified token, never from the request.

use std::sync::Arc;

use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, FromRequest, FromRequestParts, Path, Request, State};
use axum::http::{header, request::Parts, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use time::OffsetDateTime;
use timelex_auth::{Caller, Kind, Verifier};
use timelex_identity::Permission;
use uuid::Uuid;

use crate::error::StoreError;
use crate::guard::{check_number_guard, GuardEvidence};
use crate::store::{
    Actor, ClientStyle, NarrativeRecord, NarrativeTemplate, NewNarrativeRecord, NewNarrativeTemplate,
    PutClientStyle, Store,
};
use crate::style::{check_style, ClientStyleConfig};
use crate::templates::{generate_narrative, ActivityKind, NarrativeInput};
use crate::NARRATIVE_CONTRACT_VERSION;

/// Largest request body accepted (also enforced at the gateway).
pub const MAX_BODY_BYTES: usize = 64 * 1024;

/// What every handler needs.
#[derive(Clone)]
pub struct AppState {
    store: Store,
    verifier: Arc<Verifier>,
}

/// Build the router. Kept apart from `main` so tests can call it without a socket.
pub fn router(store: Store, verifier: Verifier) -> Router {
    let router = Router::new()
        .route("/health", get(health))
        .route("/v1/meta", get(meta))
        .route("/v1/templates", get(list_templates).post(create_template))
        .route(
            "/v1/client-styles/{client_id}",
            get(get_client_style).put(put_client_style),
        )
        .route(
            "/v1/narratives",
            get(list_narratives).post(generate_narrative_handler),
        )
        .route(
            "/v1/narratives/check",
            axum::routing::post(check_narrative_handler),
        )
        .fallback(|| async { ApiError::NotFound })
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(AppState {
            store,
            verifier: Arc::new(verifier),
        });
    timelex_telemetry::instrument(router, "narrative")
}

// ---------- errors: RFC 9457 problem details ----------

/// Every failure the HTTP layer can report. Bodies never contain secrets or internal details.
#[derive(Debug)]
pub enum ApiError {
    Unauthorized,
    Forbidden,
    BadRequest(String),
    Conflict(String),
    NotFound,
    TooLarge,
    Unavailable,
    Internal,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, slug, title, detail): (StatusCode, &str, &str, Option<String>) = match self {
            ApiError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthenticated", "Unauthorized", None),
            ApiError::Forbidden => (StatusCode::FORBIDDEN, "forbidden", "Forbidden", None),
            ApiError::BadRequest(detail) => (
                StatusCode::BAD_REQUEST,
                "invalid-request",
                "Invalid request",
                Some(detail),
            ),
            ApiError::Conflict(detail) => (StatusCode::CONFLICT, "conflict", "Conflict", Some(detail)),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not-found", "Not found", None),
            ApiError::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "too-large",
                "Request too large",
                None,
            ),
            ApiError::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                "Service unavailable",
                None,
            ),
            ApiError::Internal => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "Internal error",
                None,
            ),
        };
        let mut body = json!({
            "type": format!("urn:timelex:problem:{slug}"),
            "title": title,
            "status": status.as_u16(),
        });
        if let Some(detail) = detail {
            body["detail"] = detail.into();
        }
        let mut response = (status, Json(body)).into_response();
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/problem+json"),
        );
        if status == StatusCode::UNAUTHORIZED {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        response
    }
}

impl From<StoreError> for ApiError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Invalid(message) => ApiError::BadRequest(message.to_owned()),
            StoreError::Conflict(message) => ApiError::Conflict(message.to_owned()),
            StoreError::NotFound => ApiError::NotFound,
            StoreError::Internal(message) => {
                tracing::error!(error = %message, "store failure");
                ApiError::Internal
            }
        }
    }
}

// ---------- authentication of the *caller* (the gateway) ----------

/// A verified internal token. Extracting it is what "this route needs a caller" means.
struct Verified(Caller);

impl FromRequestParts<AppState> for Verified {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .ok_or(ApiError::Unauthorized)?;
        match state.verifier.verify(token) {
            Ok(verified) => Ok(Verified(verified.caller)),
            Err(reason) => {
                tracing::warn!(?reason, "internal token rejected");
                Err(ApiError::Unauthorized)
            }
        }
    }
}

impl Verified {
    fn require_principal(self, permission: Permission) -> Result<Actor, ApiError> {
        if self.0.kind() != Kind::Principal {
            return Err(ApiError::Forbidden);
        }
        match self.0 {
            Caller::Principal(principal) if principal.permissions.contains(&permission) => {
                Ok(Actor::from(&principal))
            }
            _ => Err(ApiError::Forbidden),
        }
    }
}

/// `Json<T>` with our error bodies. The detail is fixed text: serde's own message can echo values.
struct Body<T>(T);

impl<T, S> FromRequest<S> for Body<T>
where
    Json<T>: FromRequest<S, Rejection = JsonRejection>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, ApiError> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(Body(value)),
            Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => Err(ApiError::TooLarge),
            Err(_) => Err(ApiError::BadRequest(
                "the request body is not valid for this operation".into(),
            )),
        }
    }
}

// ---------- wire types (camelCase JSON) ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MetaJson {
    name: &'static str,
    version: &'static str,
    stage: &'static str,
    contracts: MetaContractsJson,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MetaContractsJson {
    narrative: &'static str,
    activity_event: &'static str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CreateTemplateBody {
    activity_kind: String,
    template_key: String,
    pattern: String,
    #[serde(default = "default_true")]
    active: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NarrativeTemplateJson {
    id: Uuid,
    activity_kind: String,
    template_key: String,
    pattern: String,
    active: bool,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

impl From<&NarrativeTemplate> for NarrativeTemplateJson {
    fn from(row: &NarrativeTemplate) -> Self {
        Self {
            id: row.id,
            activity_kind: row.activity_kind.clone(),
            template_key: row.template_key.clone(),
            pattern: row.pattern.clone(),
            active: row.active,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PutClientStyleBody {
    tone: String,
    max_length: i32,
    prohibited_terms: Vec<String>,
    prefer_active_voice: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClientStyleJson {
    client_id: String,
    tone: String,
    max_length: i32,
    prohibited_terms: Vec<String>,
    prefer_active_voice: bool,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

impl From<&ClientStyle> for ClientStyleJson {
    fn from(row: &ClientStyle) -> Self {
        Self {
            client_id: row.client_id.clone(),
            tone: row.tone.clone(),
            max_length: row.max_length,
            prohibited_terms: row.prohibited_terms.clone(),
            prefer_active_voice: row.prefer_active_voice,
            updated_at: row.updated_at,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NarrativeJson {
    id: Uuid,
    matter_id: String,
    client_id: String,
    template_key: String,
    rendered_text: String,
    cited_event_ids: Vec<String>,
    guard_passed: bool,
    fallback_used: bool,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
}

impl From<&NarrativeRecord> for NarrativeJson {
    fn from(row: &NarrativeRecord) -> Self {
        Self {
            id: row.id,
            matter_id: row.matter_id.clone(),
            client_id: row.client_id.clone(),
            template_key: row.template_key.clone(),
            rendered_text: row.rendered_text.clone(),
            cited_event_ids: row.cited_event_ids.clone(),
            guard_passed: row.guard_passed,
            fallback_used: row.fallback_used,
            created_at: row.created_at,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct GenerateNarrativeBody {
    matter_id: String,
    client_id: String,
    activity_kind: String,
    date: String,
    duration_seconds: u64,
    cited_event_ids: Vec<String>,
    #[serde(default)]
    matter_reference: Option<String>,
    #[serde(default)]
    subject_title: Option<String>,
    #[serde(default)]
    document_title: Option<String>,
    #[serde(default)]
    participants: Vec<String>,
    #[serde(default)]
    evidence_texts: Vec<String>,
    #[serde(default)]
    template_key: Option<String>,
    #[serde(default)]
    candidate_text: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CheckNarrativeBody {
    candidate_text: String,
    cited_event_ids: Vec<String>,
    evidence_event_ids: Vec<String>,
    #[serde(default)]
    evidence_texts: Vec<String>,
    #[serde(default)]
    dates: Vec<String>,
    #[serde(default)]
    durations_seconds: Vec<u64>,
    #[serde(default)]
    allowed_units: Vec<u64>,
    #[serde(default)]
    client_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CheckNarrativeResponseJson {
    passed: bool,
    guard_passed: bool,
    style_passed: bool,
    checked_tokens: usize,
    violations: Vec<String>,
    style_violations: Vec<String>,
}

// ---------- handlers ----------

async fn health(State(state): State<AppState>) -> Result<Json<serde_json::Value>, ApiError> {
    state.store.ping().await.map_err(|_| ApiError::Unavailable)?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn meta() -> Json<MetaJson> {
    Json(MetaJson {
        name: "timelex-narrative-service",
        version: env!("CARGO_PKG_VERSION"),
        stage: "pre-alpha",
        contracts: MetaContractsJson {
            narrative: NARRATIVE_CONTRACT_VERSION,
            activity_event: timelex_types::ACTIVITY_EVENT_SCHEMA_VERSION,
        },
    })
}

async fn list_templates(
    State(state): State<AppState>,
    caller: Verified,
) -> Result<Json<Vec<NarrativeTemplateJson>>, ApiError> {
    let actor = caller.require_principal(Permission::TimeRead)?;
    let rows = state.store.list_templates(actor).await?;
    Ok(Json(rows.iter().map(NarrativeTemplateJson::from).collect()))
}

async fn create_template(
    State(state): State<AppState>,
    caller: Verified,
    Body(body): Body<CreateTemplateBody>,
) -> Result<(StatusCode, Json<NarrativeTemplateJson>), ApiError> {
    let actor = caller.require_principal(Permission::SettingsManage)?;
    let row = state
        .store
        .create_template(
            actor,
            NewNarrativeTemplate {
                activity_kind: body.activity_kind,
                template_key: body.template_key,
                pattern: body.pattern,
                active: body.active,
            },
        )
        .await?;
    Ok((StatusCode::CREATED, Json(NarrativeTemplateJson::from(&row))))
}

async fn get_client_style(
    State(state): State<AppState>,
    caller: Verified,
    Path(client_id): Path<String>,
) -> Result<Json<ClientStyleJson>, ApiError> {
    let actor = caller.require_principal(Permission::TimeRead)?;
    let row = state.store.get_client_style(actor, &client_id).await?;
    Ok(Json(ClientStyleJson::from(&row)))
}

async fn put_client_style(
    State(state): State<AppState>,
    caller: Verified,
    Path(client_id): Path<String>,
    Body(body): Body<PutClientStyleBody>,
) -> Result<Json<ClientStyleJson>, ApiError> {
    let actor = caller.require_principal(Permission::SettingsManage)?;
    let row = state
        .store
        .put_client_style(
            actor,
            PutClientStyle {
                client_id,
                tone: body.tone,
                max_length: body.max_length,
                prohibited_terms: body.prohibited_terms,
                prefer_active_voice: body.prefer_active_voice,
            },
        )
        .await?;
    Ok(Json(ClientStyleJson::from(&row)))
}

async fn list_narratives(
    State(state): State<AppState>,
    caller: Verified,
) -> Result<Json<Vec<NarrativeJson>>, ApiError> {
    let actor = caller.require_principal(Permission::TimeRead)?;
    let rows = state.store.list_narratives(actor).await?;
    Ok(Json(rows.iter().map(NarrativeJson::from).collect()))
}

async fn generate_narrative_handler(
    State(state): State<AppState>,
    caller: Verified,
    Body(body): Body<GenerateNarrativeBody>,
) -> Result<(StatusCode, Json<NarrativeJson>), ApiError> {
    let actor = caller.require_principal(Permission::TimeWrite)?;
    let activity_kind = ActivityKind::parse(&body.activity_kind)
        .ok_or_else(|| ApiError::BadRequest("unknown activityKind".into()))?;
    if body.cited_event_ids.is_empty() {
        return Err(ApiError::BadRequest(
            "at least one citedEventId is required".into(),
        ));
    }
    if body.date.trim().len() != 10 {
        return Err(ApiError::BadRequest("date must be YYYY-MM-DD".into()));
    }
    if let Some(candidate) = &body.candidate_text {
        let len = candidate.trim().chars().count();
        if len == 0 || len > 2000 {
            return Err(ApiError::BadRequest(
                "candidateText must be 1 to 2000 characters".into(),
            ));
        }
    }

    let style = match state.store.get_client_style(actor, &body.client_id).await {
        Ok(row) => ClientStyleConfig::from(&row),
        Err(StoreError::NotFound) => ClientStyleConfig::default(),
        Err(err) => return Err(err.into()),
    };

    let custom_pattern = if let Some(key) = body.template_key.as_deref() {
        state
            .store
            .get_active_template_by_key(actor, key)
            .await?
            .map(|t| t.pattern)
    } else {
        None
    };

    let generated = generate_narrative(
        &NarrativeInput {
            matter_id: body.matter_id.clone(),
            client_id: body.client_id.clone(),
            activity_kind,
            date: body.date,
            duration_seconds: body.duration_seconds,
            cited_event_ids: body.cited_event_ids.clone(),
            matter_reference: body.matter_reference,
            subject_title: body.subject_title,
            document_title: body.document_title,
            participants: body.participants,
            evidence_texts: body.evidence_texts,
            template_key: body.template_key,
            candidate_text: body.candidate_text,
        },
        &style,
        custom_pattern.as_deref(),
    );

    let row = state
        .store
        .create_narrative(
            actor,
            NewNarrativeRecord {
                matter_id: body.matter_id,
                client_id: body.client_id,
                template_key: generated.template_key,
                rendered_text: generated.rendered_text,
                cited_event_ids: body.cited_event_ids,
                guard_passed: generated.guard_passed,
                fallback_used: generated.fallback_used,
            },
        )
        .await?;

    Ok((StatusCode::CREATED, Json(NarrativeJson::from(&row))))
}

async fn check_narrative_handler(
    State(state): State<AppState>,
    caller: Verified,
    Body(body): Body<CheckNarrativeBody>,
) -> Result<Json<CheckNarrativeResponseJson>, ApiError> {
    let actor = caller.require_principal(Permission::TimeRead)?;
    let style = if let Some(client_id) = body.client_id.as_deref() {
        match state.store.get_client_style(actor, client_id).await {
            Ok(row) => ClientStyleConfig::from(&row),
            Err(StoreError::NotFound) => ClientStyleConfig::default(),
            Err(err) => return Err(err.into()),
        }
    } else {
        ClientStyleConfig::default()
    };

    let guard_report = check_number_guard(
        &body.candidate_text,
        &GuardEvidence {
            cited_event_ids: body.cited_event_ids,
            evidence_event_ids: body.evidence_event_ids,
            evidence_texts: body.evidence_texts,
            dates: body.dates,
            durations_seconds: body.durations_seconds,
            allowed_units: body.allowed_units,
        },
    );
    let style_report = check_style(&body.candidate_text, &style);

    Ok(Json(CheckNarrativeResponseJson {
        passed: guard_report.passed && style_report.passed,
        guard_passed: guard_report.passed,
        style_passed: style_report.passed,
        checked_tokens: guard_report.checked_tokens,
        violations: guard_report.violations,
        style_violations: style_report.violations,
    }))
}

#[cfg(test)]
mod tests {
    use axum::body::Body as HttpBody;
    use axum::http::{Method, Request, StatusCode};
    use http_body_util::BodyExt;
    use sqlx::postgres::PgConnectOptions;
    use timelex_auth::{generate_keypair, Caller, Principal, Signer, Verifier};
    use timelex_db::TenantPool;
    use timelex_identity::{ApiKeyId, Permission, TenantId, UserId};
    use tower::ServiceExt;
    use uuid::Uuid;

    use super::*;

    fn offline_router() -> (Router, Signer) {
        let opts: PgConnectOptions = "postgres://postgres@127.0.0.1:1/postgres".parse().unwrap();
        let pool = TenantPool::from_pool(sqlx::PgPool::connect_lazy_with(opts));
        let keypair = generate_keypair().unwrap();
        let signer = Signer::from_base64("k1", &keypair.private_pkcs8_base64).unwrap();
        let verifier = Verifier::from_config("narrative", &format!("k1={}", keypair.public_base64)).unwrap();
        (router(Store::new(pool), verifier), signer)
    }

    #[tokio::test]
    async fn meta_endpoint_returns_service_and_contract_versions() {
        let (app, _) = offline_router();
        let response = app
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/v1/meta")
                    .body(HttpBody::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["name"], "timelex-narrative-service");
        assert_eq!(body["stage"], "pre-alpha");
        assert_eq!(body["contracts"]["narrative"], "0.1.0");
        assert_eq!(body["contracts"]["activityEvent"], "1.0");
    }

    #[tokio::test]
    async fn protected_routes_reject_missing_and_underprivileged_tokens() {
        let (app, signer) = offline_router();
        let unauth = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/v1/templates")
                    .body(HttpBody::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        let read_only = signer
            .sign(
                "narrative",
                &Caller::Principal(Principal {
                    tenant: TenantId::from_uuid(Uuid::new_v4()),
                    user: UserId::from_uuid(Uuid::new_v4()),
                    key: ApiKeyId::from_uuid(Uuid::new_v4()),
                    permissions: [Permission::TimeRead].into_iter().collect(),
                }),
            )
            .unwrap();
        let forbidden = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/v1/templates")
                    .header(header::AUTHORIZATION, format!("Bearer {read_only}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(HttpBody::from(
                        json!({"activityKind": "meeting", "templateKey": "t1", "pattern": "Attended meeting"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn check_narrative_route_enforces_guard_offline() {
        let (app, signer) = offline_router();
        let read_token = signer
            .sign(
                "narrative",
                &Caller::Principal(Principal {
                    tenant: TenantId::from_uuid(Uuid::new_v4()),
                    user: UserId::from_uuid(Uuid::new_v4()),
                    key: ApiKeyId::from_uuid(Uuid::new_v4()),
                    permissions: [Permission::TimeRead].into_iter().collect(),
                }),
            )
            .unwrap();

        let ok_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/v1/narratives/check")
                    .header(header::AUTHORIZATION, format!("Bearer {read_token}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(HttpBody::from(
                        json!({
                            "candidateText": "Conducted telephone conference on 2026-12-04 (0.3 h).",
                            "citedEventIds": ["evt-1"],
                            "evidenceEventIds": ["evt-1"],
                            "dates": ["2026-12-04"],
                            "durationsSeconds": [1080]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_res.status(), StatusCode::OK);
        let ok_bytes = ok_res.into_body().collect().await.unwrap().to_bytes();
        let ok_json: serde_json::Value = serde_json::from_slice(&ok_bytes).unwrap();
        assert_eq!(ok_json["passed"], true);
        assert_eq!(ok_json["guardPassed"], true);
        assert_eq!(ok_json["stylePassed"], true);

        let bad_res = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/v1/narratives/check")
                    .header(header::AUTHORIZATION, format!("Bearer {read_token}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(HttpBody::from(
                        json!({
                            "candidateText": "Conducted telephone conference on 2026-12-04 (2.5 h).",
                            "citedEventIds": ["evt-1"],
                            "evidenceEventIds": ["evt-1"],
                            "dates": ["2026-12-04"],
                            "durationsSeconds": [1080]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_res.status(), StatusCode::OK);
        let bad_bytes = bad_res.into_body().collect().await.unwrap().to_bytes();
        let bad_json: serde_json::Value = serde_json::from_slice(&bad_bytes).unwrap();
        assert_eq!(bad_json["passed"], false);
        assert_eq!(bad_json["guardPassed"], false);
    }
}
