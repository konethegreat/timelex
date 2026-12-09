// Written by Kone Tshivhinda & Claude
//! Integration tests for capture-hub gap detection and capture health alerts (P2-08 / P2-09).

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::json;
use time::macros::datetime;
use time::{Duration, OffsetDateTime};
use timelex_auth::{generate_keypair, Caller, Principal, Signer, Verifier};
use timelex_capture_service::{
    detect_gaps, evaluate_health, http, ActivitySignal, Actor, AlertKind, AlertSeverity, CaptureHealthReport,
    CaptureStore, Clock, ConnectorHealthInput, GapKind, GapReport, GapThresholds, HealthStatus,
    HealthThresholds, PostedInterval, MIGRATIONS,
};
use timelex_db::testing::{setup as setup_db, ServiceUnderTest, TestDb};
use timelex_identity::{ApiKeyId, Permission, TenantId, UserId};
use timelex_types as types;
use timelex_types::{ActivityEvent, ActivityKind, SourceSystem};
use tower::ServiceExt;
use uuid::Uuid;

#[allow(clippy::too_many_arguments)]
fn make_event(
    tenant: TenantId,
    user: UserId,
    system: SourceSystem,
    kind: ActivityKind,
    source_id: &str,
    started_at: OffsetDateTime,
    ended_at: OffsetDateTime,
    title: Option<&str>,
) -> ActivityEvent {
    let mut event = ActivityEvent {
        schema_version: types::ACTIVITY_EVENT_SCHEMA_VERSION.to_owned(),
        id: String::new(),
        tenant_id: format!("tn_{}", tenant.to_hex32()),
        source: types::Source {
            system,
            source_id: source_id.to_owned(),
        },
        kind,
        actor: types::Actor {
            user_id: format!("us_{}", user.as_uuid().simple()),
        },
        started_at,
        ended_at,
        captured_at: ended_at + Duration::seconds(10),
        subject: title.map(|t| types::Subject {
            title: Some(t.to_owned()),
            ..types::Subject::default()
        }),
        content_ref: None,
        privacy: types::Privacy {
            content_captured: false,
            redaction_applied: false,
        },
    };
    event.id = event.expected_id();
    event
}

#[test]
fn pipeline_from_activity_events_to_gap_report_and_health_alerts() {
    let tenant = TenantId::from_uuid(Uuid::new_v4());
    let user = UserId::from_uuid(Uuid::new_v4());
    let w_start = datetime!(2026-12-09 08:00:00 UTC);
    let w_end = datetime!(2026-12-09 12:00:00 UTC);

    // Event 1: 1h meeting (08:30-09:30), partially posted (08:30-09:00) -> 30m UnpostedCalendar.
    let meeting = make_event(
        tenant,
        user,
        SourceSystem::GoogleCalendar,
        ActivityKind::Meeting,
        "cal-1",
        datetime!(2026-12-09 08:30:00 UTC),
        datetime!(2026-12-09 09:30:00 UTC),
        Some("Client strategy call"),
    );
    // Event 2: 20m document edit (09:45-10:05), unposted -> 20m UnpostedActivity.
    let doc = make_event(
        tenant,
        user,
        SourceSystem::DesktopAgent,
        ActivityKind::DocumentEdit,
        "doc-1",
        datetime!(2026-12-09 09:45:00 UTC),
        datetime!(2026-12-09 10:05:00 UTC),
        Some("Heads of argument.docx"),
    );
    // Event 3: 15m call (11:45-12:00) -> leaves 1h40m silence (10:05-11:45), below 2h threshold.
    let call = make_event(
        tenant,
        user,
        SourceSystem::Manual,
        ActivityKind::Call,
        "call-1",
        datetime!(2026-12-09 11:45:00 UTC),
        datetime!(2026-12-09 12:00:00 UTC),
        Some("Follow-up call"),
    );

    let signals: Vec<ActivitySignal> = [&meeting, &doc, &call]
        .into_iter()
        .map(ActivitySignal::from)
        .collect();

    // Adjacent posted intervals that cover 08:30-09:00 and 11:45-12:00.
    let posted = vec![
        PostedInterval {
            started_at: datetime!(2026-12-09 08:30:00 UTC),
            ended_at: datetime!(2026-12-09 08:45:00 UTC),
        },
        PostedInterval {
            started_at: datetime!(2026-12-09 08:45:00 UTC),
            ended_at: datetime!(2026-12-09 09:00:00 UTC),
        },
        PostedInterval {
            started_at: datetime!(2026-12-09 11:45:00 UTC),
            ended_at: datetime!(2026-12-09 12:00:00 UTC),
        },
    ];

    let gap_report = detect_gaps(w_start, w_end, &signals, &posted, GapThresholds::default()).unwrap();
    assert_eq!(gap_report.gaps.len(), 2);
    assert_eq!(gap_report.gaps[0].kind, GapKind::UnpostedCalendar);
    assert_eq!(gap_report.gaps[0].duration_seconds, 1_800);
    assert_eq!(gap_report.gaps[1].kind, GapKind::UnpostedActivity);
    assert_eq!(gap_report.gaps[1].duration_seconds, 1_200);
    assert_eq!(gap_report.total_unposted_seconds, 3_000);
    assert_eq!(gap_report.total_silence_seconds, 0);

    let health = evaluate_health(
        w_end,
        &[ConnectorHealthInput {
            connector: "google_calendar".into(),
            last_cursor_updated_at: Some(w_end - Duration::minutes(5)),
            last_event_captured_at: Some(w_end - Duration::minutes(10)),
            consecutive_failures: 0,
            last_error: None,
            subscription_expires_at: Some(w_end + Duration::hours(12)),
        }],
        gap_report,
        HealthThresholds::default(),
    )
    .unwrap();

    assert_eq!(health.status, HealthStatus::Degraded);
    assert_eq!(health.alerts.len(), 2);
    assert!(health
        .alerts
        .iter()
        .any(|a| a.kind == AlertKind::SubscriptionExpiring && a.severity == AlertSeverity::Warning));
    assert!(health
        .alerts
        .iter()
        .any(|a| a.kind == AlertKind::CaptureGapDetected && a.severity == AlertSeverity::Warning));
}

#[test]
fn clamps_signals_crossing_window_boundaries_and_ignores_outside_signals() {
    let w_start = datetime!(2026-12-09 09:00:00 UTC);
    let w_end = datetime!(2026-12-09 10:00:00 UTC);

    let signals = vec![
        // Completely before window: ignored.
        ActivitySignal {
            id: Some("ae_before".into()),
            kind: ActivityKind::EmailSent,
            source_system: Some(SourceSystem::M365Mail),
            started_at: datetime!(2026-12-09 07:00:00 UTC),
            ended_at: datetime!(2026-12-09 08:00:00 UTC),
            title: None,
        },
        // Crosses window_start (08:30-09:20) -> clamped to 09:00-09:20 (20m).
        ActivitySignal {
            id: Some("ae_cross_start".into()),
            kind: ActivityKind::Meeting,
            source_system: Some(SourceSystem::M365Calendar),
            started_at: datetime!(2026-12-09 08:30:00 UTC),
            ended_at: datetime!(2026-12-09 09:20:00 UTC),
            title: Some("Morning standup".into()),
        },
    ];

    let report = detect_gaps(
        w_start,
        w_end,
        &signals,
        &[],
        GapThresholds {
            min_gap_duration: Duration::minutes(6),
            max_silence_duration: None,
        },
    )
    .unwrap();

    assert_eq!(report.signal_count, 1);
    assert_eq!(report.gaps.len(), 1);
    assert_eq!(report.gaps[0].started_at, datetime!(2026-12-09 09:00:00 UTC));
    assert_eq!(report.gaps[0].ended_at, datetime!(2026-12-09 09:20:00 UTC));
    assert_eq!(report.gaps[0].duration_seconds, 1_200);
}

#[test]
fn health_validation_rejects_duplicate_connectors_and_bad_thresholds() {
    let now = datetime!(2026-12-09 12:00:00 UTC);
    let empty_gap = GapReport {
        window_start: now - Duration::hours(1),
        window_end: now,
        signal_count: 0,
        posted_count: 0,
        gaps: vec![],
        total_unposted_seconds: 0,
        total_silence_seconds: 0,
    };

    let dup = evaluate_health(
        now,
        &[
            ConnectorHealthInput {
                connector: "m365_mail".into(),
                last_cursor_updated_at: Some(now),
                last_event_captured_at: None,
                consecutive_failures: 0,
                last_error: None,
                subscription_expires_at: None,
            },
            ConnectorHealthInput {
                connector: "m365_mail".into(),
                last_cursor_updated_at: Some(now),
                last_event_captured_at: None,
                consecutive_failures: 0,
                last_error: None,
                subscription_expires_at: None,
            },
        ],
        empty_gap.clone(),
        HealthThresholds::default(),
    );
    assert!(dup.is_err());

    let bad_failures = evaluate_health(
        now,
        &[],
        empty_gap,
        HealthThresholds {
            consecutive_failure_warning: 5,
            consecutive_failure_critical: 2,
            ..HealthThresholds::default()
        },
    );
    assert!(bad_failures.is_err());
}

// ---------- DB + HTTP integration tests (run when TIMELEX_TEST_DATABASE_URL is set) ----------

#[derive(Clone)]
struct TestClock(Arc<Mutex<OffsetDateTime>>);

impl TestClock {
    fn new(now: OffsetDateTime) -> Self {
        Self(Arc::new(Mutex::new(now)))
    }

    fn clock(&self) -> Clock {
        let t = self.0.clone();
        Arc::new(move || *t.lock().unwrap())
    }
}

struct DbEnv {
    _db: TestDb,
    store: CaptureStore,
    app: axum::Router,
    signer: Signer,
    tenant_a: TenantId,
    tenant_b: TenantId,
    user: UserId,
    now: OffsetDateTime,
}

async fn db_env() -> Option<DbEnv> {
    let db = setup_db(&ServiceUnderTest {
        service: "capture",
        migrations: &MIGRATIONS,
    })
    .await?;
    let (_, tenants) = db.service_pool().await;
    let now = OffsetDateTime::now_utc().replace_nanosecond(0).unwrap();
    let clock = TestClock::new(now);
    let store = CaptureStore::with_clock(tenants, clock.clock());
    let keys = generate_keypair().unwrap();
    let signer = Signer::from_base64("test-key", &keys.private_pkcs8_base64).unwrap();
    let verifier = Verifier::from_config("capture", &format!("test-key={}", keys.public_base64)).unwrap();
    let app = http::router_with_clock(store.clone(), verifier, clock.clock());
    Some(DbEnv {
        _db: db,
        store,
        app,
        signer,
        tenant_a: TenantId::from_uuid(Uuid::new_v4()),
        tenant_b: TenantId::from_uuid(Uuid::new_v4()),
        user: UserId::from_uuid(Uuid::new_v4()),
        now,
    })
}

fn token_for(env: &DbEnv, tenant: TenantId, permissions: &[Permission]) -> String {
    let caller = Caller::Principal(Principal {
        tenant,
        user: env.user,
        key: ApiKeyId::from_uuid(Uuid::new_v4()),
        permissions: permissions.iter().copied().collect(),
    });
    env.signer.sign_at("capture", &caller, env.now).unwrap()
}

#[tokio::test]
async fn store_and_http_gap_detection_and_health_alerts_respect_tenancy_and_permissions() {
    let Some(env) = db_env().await else {
        return;
    };

    // Seed an unposted meeting for tenant_a and a cursor for tenant_b.
    let meeting = make_event(
        env.tenant_a,
        env.user,
        SourceSystem::M365Calendar,
        ActivityKind::Meeting,
        "m365-mtg-1",
        env.now - Duration::hours(2),
        env.now - Duration::hours(1),
        Some("Partner sync"),
    );
    env.store
        .ingest(
            Actor {
                tenant: env.tenant_a,
                user: env.user,
                permissions: [Permission::CaptureWrite].into_iter().collect(),
            },
            meeting,
        )
        .await
        .unwrap();

    // Unauthenticated request -> 401.
    let unauth = env
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/v1/health/alerts")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // Missing time:read permission -> 403.
    let write_only = token_for(&env, env.tenant_a, &[Permission::CaptureWrite]);
    let forbidden = env
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/v1/health/alerts")
                .header(header::AUTHORIZATION, format!("Bearer {write_only}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

    // Valid POST /v1/gaps/check for tenant_a -> 200 with 1 UnpostedCalendar gap.
    let reader_a = token_for(&env, env.tenant_a, &[Permission::TimeRead]);
    let gap_req = json!({
        "windowStart": (env.now - Duration::hours(3)).format(&time::format_description::well_known::Rfc3339).unwrap(),
        "windowEnd": env.now.format(&time::format_description::well_known::Rfc3339).unwrap(),
        "postedIntervals": [],
        "maxSilenceSeconds": 0
    });
    let resp = env
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/gaps/check")
                .header(header::AUTHORIZATION, format!("Bearer {reader_a}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(gap_req.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let report: GapReport = serde_json::from_slice(&body).unwrap();
    assert_eq!(report.gaps.len(), 1);
    assert_eq!(report.gaps[0].kind, GapKind::UnpostedCalendar);
    assert_eq!(report.total_unposted_seconds, 3_600);

    // Tenant B sees zero signals in the same window (RLS isolation).
    let reader_b = token_for(&env, env.tenant_b, &[Permission::TimeRead]);
    let resp_b = env
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/gaps/check")
                .header(header::AUTHORIZATION, format!("Bearer {reader_b}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(gap_req.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp_b.status(), StatusCode::OK);
    let body_b = resp_b.into_body().collect().await.unwrap().to_bytes();
    let report_b: GapReport = serde_json::from_slice(&body_b).unwrap();
    assert_eq!(report_b.signal_count, 0);
    assert_eq!(report_b.total_unposted_seconds, 0);

    // POST /v1/health/alerts with an expired subscription -> Unhealthy.
    let health_req = json!({
        "connectors": [{
            "connector": "m365_calendar",
            "lastCursorUpdatedAt": (env.now - Duration::hours(1)).format(&time::format_description::well_known::Rfc3339).unwrap(),
            "consecutiveFailures": 0,
            "subscriptionExpiresAt": (env.now - Duration::minutes(5)).format(&time::format_description::well_known::Rfc3339).unwrap()
        }]
    });
    let health_resp = env
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/health/alerts")
                .header(header::AUTHORIZATION, format!("Bearer {reader_a}"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(health_req.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health_resp.status(), StatusCode::OK);
    let health_body = health_resp.into_body().collect().await.unwrap().to_bytes();
    let health_report: CaptureHealthReport = serde_json::from_slice(&health_body).unwrap();
    assert_eq!(health_report.status, HealthStatus::Unhealthy);
    assert!(health_report
        .alerts
        .iter()
        .any(|a| a.kind == AlertKind::SubscriptionExpired));
}
