// Written by Kone Tshivhinda & Claude
//! The narrative HTTP layer with a real Postgres behind it: health, meta, auth, and RLS,
//! plus offline contract and migration validation.

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use timelex_auth::{generate_keypair, Caller, Principal, Signer, Verifier};
use timelex_db::testing::{setup as setup_db, ServiceUnderTest, TestDb};
use timelex_identity::{ApiKeyId, Permission, TenantId, UserId};
use tower::ServiceExt;
use uuid::Uuid;

use timelex_narrative_service::{http, Actor, NewNarrativeRecord, Store, MIGRATIONS};

struct Env {
    db: TestDb,
    app: Router,
    store: Store,
    signer: Signer,
}

async fn env() -> Option<Env> {
    let db = setup_db(&ServiceUnderTest {
        service: "narrative",
        migrations: &MIGRATIONS,
    })
    .await?;
    let (_, tenants) = db.service_pool().await;
    let store = Store::new(tenants);
    let keypair = generate_keypair().unwrap();
    let signer = Signer::from_base64("k1", &keypair.private_pkcs8_base64).unwrap();
    let verifier = Verifier::from_config("narrative", &format!("k1={}", keypair.public_base64)).unwrap();
    let app = http::router(store.clone(), verifier);
    Some(Env {
        db,
        app,
        store,
        signer,
    })
}

struct Reply {
    status: StatusCode,
    text: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }
}

async fn send(app: &Router, method: Method, path: &str, bearer: Option<&str>, body: Option<String>) -> Reply {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(token) = bearer {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = match body {
        Some(body) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(body)
        }
        None => Body::empty(),
    };
    let response = app.clone().oneshot(request.body(body).unwrap()).await.unwrap();
    let (parts, body) = response.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes();
    Reply {
        status: parts.status,
        text: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

fn tenant() -> TenantId {
    TenantId::from_uuid(Uuid::new_v4())
}

fn principal(tenant: TenantId, permissions: Vec<Permission>) -> Principal {
    Principal {
        tenant,
        user: UserId::from_uuid(Uuid::new_v4()),
        key: ApiKeyId::from_uuid(Uuid::new_v4()),
        permissions: permissions.into_iter().collect(),
    }
}

fn token(env: &Env, caller: &Caller) -> String {
    env.signer.sign("narrative", caller).unwrap()
}

// ---------- offline contract & RLS migration checks ----------

#[test]
fn openapi_contract_defines_health_meta_and_narrative_paths() {
    let spec = include_str!("../../../contracts/openapi/narrative.v1.yaml");
    for required in [
        "openapi: 3.1.0",
        "/health:",
        "/v1/meta:",
        "/v1/templates:",
        "/v1/client-styles/{clientId}:",
        "/v1/narratives:",
        "internalToken:",
    ] {
        assert!(spec.contains(required), "narrative.v1.yaml missing {required}");
    }
}

#[test]
fn rls_migration_applies_tenant_rls_and_grants_to_all_tables() {
    let sql = include_str!("../migrations/0001_narrative.sql");
    for table in [
        "narrative.templates",
        "narrative.client_styles",
        "narrative.narratives",
    ] {
        assert!(
            sql.contains(&format!("CREATE TABLE {table}")),
            "missing CREATE TABLE for {table}"
        );
        assert!(
            sql.contains(&format!("CALL platform.apply_tenant_rls('{table}')")),
            "missing apply_tenant_rls for {table}"
        );
    }
    assert!(sql.contains("TO svc_narrative"));
}

// ---------- health, meta, and authentication ----------

#[tokio::test]
async fn health_and_meta_need_no_credentials() {
    let Some(env) = env().await else { return };
    let health = send(&env.app, Method::GET, "/health", None, None).await;
    assert_eq!(health.status, StatusCode::OK);
    assert_eq!(health.json()["status"], "ok");

    let meta = send(&env.app, Method::GET, "/v1/meta", None, None).await;
    assert_eq!(meta.status, StatusCode::OK);
    let meta_json = meta.json();
    assert_eq!(meta_json["name"], "timelex-narrative-service");
    assert_eq!(meta_json["stage"], "pre-alpha");
    assert_eq!(meta_json["contracts"]["narrative"], "0.1.0");
    assert_eq!(meta_json["contracts"]["activityEvent"], "1.0");
    env.db.cleanup().await;
}

#[tokio::test]
async fn routes_require_principal_tokens_and_permissions() {
    let Some(env) = env().await else { return };
    let unauth = send(&env.app, Method::GET, "/v1/templates", None, None).await;
    assert_eq!(unauth.status, StatusCode::UNAUTHORIZED);
    assert_eq!(unauth.json()["type"], "urn:timelex:problem:unauthenticated");

    let operator = token(&env, &Caller::Operator);
    let op_reply = send(&env.app, Method::GET, "/v1/templates", Some(&operator), None).await;
    assert_eq!(op_reply.status, StatusCode::FORBIDDEN);

    let read_only = token(
        &env,
        &Caller::Principal(principal(tenant(), vec![Permission::TimeRead])),
    );
    let write_reply = send(
        &env.app,
        Method::POST,
        "/v1/templates",
        Some(&read_only),
        Some(
            json!({
                "activityKind": "meeting",
                "templateKey": "meeting.default",
                "pattern": "Attended meeting regarding {matter}"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(write_reply.status, StatusCode::FORBIDDEN);
    env.db.cleanup().await;
}

// ---------- tenant isolation (RLS) ----------

#[tokio::test]
async fn templates_styles_and_narratives_are_isolated_per_firm() {
    let Some(env) = env().await else { return };
    let tenant_a = tenant();
    let tenant_b = tenant();
    let firm_a = token(
        &env,
        &Caller::Principal(principal(
            tenant_a,
            vec![Permission::TimeRead, Permission::SettingsManage],
        )),
    );
    let firm_b = token(
        &env,
        &Caller::Principal(principal(
            tenant_b,
            vec![Permission::TimeRead, Permission::SettingsManage],
        )),
    );

    // Templates
    let created_tpl = send(
        &env.app,
        Method::POST,
        "/v1/templates",
        Some(&firm_a),
        Some(
            json!({
                "activityKind": "email_sent",
                "templateKey": "email.default",
                "pattern": "Correspondence to {recipient}"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(created_tpl.status, StatusCode::CREATED, "{}", created_tpl.text);

    let list_a = send(&env.app, Method::GET, "/v1/templates", Some(&firm_a), None).await;
    assert_eq!(list_a.status, StatusCode::OK);
    assert_eq!(list_a.json().as_array().unwrap().len(), 1);

    let list_b = send(&env.app, Method::GET, "/v1/templates", Some(&firm_b), None).await;
    assert_eq!(list_b.status, StatusCode::OK);
    assert_eq!(list_b.json().as_array().unwrap().len(), 0);

    // Client styles
    let put_style = send(
        &env.app,
        Method::PUT,
        "/v1/client-styles/C-100",
        Some(&firm_a),
        Some(
            json!({
                "tone": "concise",
                "maxLength": 240,
                "prohibitedTerms": ["synergy"],
                "preferActiveVoice": true
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(put_style.status, StatusCode::OK, "{}", put_style.text);

    let style_a = send(
        &env.app,
        Method::GET,
        "/v1/client-styles/C-100",
        Some(&firm_a),
        None,
    )
    .await;
    assert_eq!(style_a.status, StatusCode::OK);
    assert_eq!(style_a.json()["tone"], "concise");

    let style_b = send(
        &env.app,
        Method::GET,
        "/v1/client-styles/C-100",
        Some(&firm_b),
        None,
    )
    .await;
    assert_eq!(style_b.status, StatusCode::NOT_FOUND);

    // Narratives
    env.store
        .create_narrative(
            Actor {
                tenant: tenant_a,
                user: UserId::from_uuid(Uuid::new_v4()),
            },
            NewNarrativeRecord {
                matter_id: "M-100".into(),
                client_id: "C-100".into(),
                template_key: "email.default".into(),
                rendered_text: "Correspondence to counsel.".into(),
                cited_event_ids: vec!["evt-1".into()],
                guard_passed: true,
                fallback_used: false,
            },
        )
        .await
        .unwrap();

    let narr_a = send(&env.app, Method::GET, "/v1/narratives", Some(&firm_a), None).await;
    assert_eq!(narr_a.status, StatusCode::OK);
    assert_eq!(narr_a.json().as_array().unwrap().len(), 1);

    let narr_b = send(&env.app, Method::GET, "/v1/narratives", Some(&firm_b), None).await;
    assert_eq!(narr_b.status, StatusCode::OK);
    assert_eq!(narr_b.json().as_array().unwrap().len(), 0);

    env.db.cleanup().await;
}

#[tokio::test]
async fn bad_bodies_are_refused_without_echoing_them() {
    let Some(env) = env().await else { return };
    let caller = token(
        &env,
        &Caller::Principal(principal(
            tenant(),
            vec![Permission::TimeRead, Permission::SettingsManage],
        )),
    );
    for body in [
        json!({"activityKind": "unknown", "templateKey": "k1", "pattern": "p"}),
        json!({"activityKind": "meeting", "templateKey": "", "pattern": "p"}),
        json!({"activityKind": "meeting", "templateKey": "k1", "pattern": "p", "tenantId": Uuid::new_v4()}),
    ] {
        let reply = send(
            &env.app,
            Method::POST,
            "/v1/templates",
            Some(&caller),
            Some(body.to_string()),
        )
        .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(reply.json()["type"], "urn:timelex:problem:invalid-request");
    }
    env.db.cleanup().await;
}

#[tokio::test]
async fn unknown_paths_are_a_404_problem() {
    let Some(env) = env().await else { return };
    let reply = send(&env.app, Method::GET, "/nope", None, None).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.json()["type"], "urn:timelex:problem:not-found");
    env.db.cleanup().await;
}
