// Written by Kone Tshivhinda & Antigravity
//! P3-12: per-call Rand cost metering and tenant spend reporting in `services/attribution`.

use std::collections::VecDeque;
use std::sync::Mutex;

use async_trait::async_trait;
use timelex_attribution_service::model_stages::{
    attribute_with_models_metered, Candidate, Outcome, ReviewCause, StageInput,
};
use timelex_attribution_service::spend::{AttributionSpendSummary, AttributionSpendTracker};
use timelex_mcp_host::{
    Completion, CompletionRequest, InMemorySpendMeter, MeterError, ModelError, ModelProvider, ModelTier,
    PriceList, Rand, RunPolicy, SpendMeter, StopReason, TenantPolicy, Usage,
};

struct Scripted {
    replies: Mutex<VecDeque<Result<String, ModelError>>>,
    calls: Mutex<usize>,
}

impl Scripted {
    fn new(replies: Vec<Result<String, ModelError>>) -> Self {
        Self {
            replies: Mutex::new(replies.into()),
            calls: Mutex::new(0),
        }
    }

    fn call_count(&self) -> usize {
        *self.calls.lock().expect("calls lock")
    }
}

#[async_trait]
impl ModelProvider for Scripted {
    async fn complete(&self, _request: CompletionRequest) -> Result<Completion, ModelError> {
        *self.calls.lock().expect("calls lock") += 1;
        let reply = self
            .replies
            .lock()
            .expect("replies lock")
            .pop_front()
            .expect("script ran out of replies");
        reply.map(|text| Completion {
            text,
            usage: Usage {
                input_tokens: 1_000,
                output_tokens: 200,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
            },
            stop_reason: StopReason::EndTurn,
        })
    }
}

fn policy() -> RunPolicy {
    RunPolicy::for_tenant(
        TenantPolicy::default(),
        PriceList::published(),
        Rand::from_micros(10_000_000),
        5,
    )
}

fn candidate(matter: &str, client: &str) -> Candidate {
    Candidate {
        matter_id: matter.to_owned(),
        client_id: client.to_owned(),
        label: format!("{matter} label"),
    }
}

fn stage_input(candidates: Vec<Candidate>) -> StageInput {
    StageInput {
        activity: "Drafting heads of argument for urgent application.".to_owned(),
        candidates,
    }
}

#[tokio::test]
async fn attribute_with_models_metered_records_escalation_costs() {
    let meter = InMemorySpendMeter::new();
    // Haiku abstains (1000 in, 200 out = 3_600 micro-rand),
    // Sonnet chooses mt_a (1000 in, 200 out = 72_000 micro-rand).
    // Total = 75_600 micro-rand (R0.075600).
    let provider = Scripted::new(vec![
        Ok(r#"{"abstain":true}"#.to_owned()),
        Ok(r#"{"matterId":"mt_a"}"#.to_owned()),
    ]);

    let outcome = attribute_with_models_metered(
        &provider,
        &policy(),
        stage_input(vec![candidate("mt_a", "cl_1")]),
        "firm-lex",
        Some("block-1"),
        &meter,
    )
    .await
    .expect("metered attribution");

    assert!(matches!(outcome, Outcome::Proposed { .. }));
    assert_eq!(outcome.report().spent, Rand::from_micros(75_600));

    let tenant = meter.tenant_report("firm-lex").expect("tenant report");
    assert_eq!(tenant.total_calls, 2);
    assert_eq!(tenant.total_spent, Rand::from_micros(75_600));
    assert_eq!(tenant.by_tier[&ModelTier::Haiku].spent, Rand::from_micros(3_600));
    assert_eq!(
        tenant.by_tier[&ModelTier::Sonnet].spent,
        Rand::from_micros(72_000)
    );
}

#[tokio::test]
async fn attribution_spend_tracker_reports_per_tenant_metrics_and_isolation() {
    let tracker = AttributionSpendTracker::new();

    // Rejects empty tenant_id before calling provider.
    let unused_provider = Scripted::new(vec![]);
    let err = tracker
        .attribute_and_record(
            &unused_provider,
            &policy(),
            stage_input(vec![candidate("mt_a", "cl_1")]),
            "   ",
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(err, MeterError::EmptyTenantId);
    assert_eq!(unused_provider.call_count(), 0);

    // Firm 1: block 1 proposed on Haiku (3_600), block 2 has no candidates (0).
    let provider_1 = Scripted::new(vec![Ok(r#"{"matterId":"mt_a"}"#.to_owned())]);
    let out1 = tracker
        .attribute_and_record(
            &provider_1,
            &policy(),
            stage_input(vec![candidate("mt_a", "cl_1")]),
            "firm-1",
            Some("blk-1"),
        )
        .await
        .expect("firm-1 blk-1");
    assert!(matches!(out1, Outcome::Proposed { .. }));

    let out2 = tracker
        .attribute_and_record(
            &provider_1,
            &policy(),
            stage_input(vec![]),
            "firm-1",
            Some("blk-2"),
        )
        .await
        .expect("firm-1 blk-2");
    assert!(matches!(
        out2,
        Outcome::Review {
            cause: ReviewCause::NoCandidates,
            ..
        }
    ));

    // Firm 2: block 1 abstains across all 3 tiers (Haiku 3_600 + Sonnet 72_000 + Opus 144_000 = 219_600).
    let provider_2 = Scripted::new(vec![
        Ok(r#"{"abstain":true}"#.to_owned()),
        Ok(r#"{"abstain":true}"#.to_owned()),
        Ok(r#"{"abstain":true}"#.to_owned()),
    ]);
    let out3 = tracker
        .attribute_and_record(
            &provider_2,
            &policy(),
            stage_input(vec![candidate("mt_b", "cl_2")]),
            "firm-2",
            Some("blk-3"),
        )
        .await
        .expect("firm-2 blk-3");
    assert!(matches!(
        out3,
        Outcome::Review {
            cause: ReviewCause::Abstained,
            ..
        }
    ));

    let report_1 = tracker.tenant_report("firm-1").expect("firm-1 summary");
    assert_eq!(report_1.blocks_evaluated, 2);
    assert_eq!(report_1.proposed_count, 1);
    assert_eq!(report_1.review_count, 1);
    assert_eq!(report_1.no_candidates_count, 1);
    assert_eq!(report_1.spend.total_calls, 1);
    assert_eq!(report_1.spend.total_spent, Rand::from_micros(3_600));
    assert_eq!(report_1.average_cost_per_block, Rand::from_micros(1_800));

    let report_2 = tracker.tenant_report("firm-2").expect("firm-2 summary");
    assert_eq!(report_2.blocks_evaluated, 1);
    assert_eq!(report_2.proposed_count, 0);
    assert_eq!(report_2.review_count, 1);
    assert_eq!(report_2.no_candidates_count, 0);
    assert_eq!(report_2.spend.total_calls, 3);
    assert_eq!(report_2.spend.total_spent, Rand::from_micros(219_600));
    assert_eq!(report_2.average_cost_per_block, Rand::from_micros(219_600));

    let all = tracker.all_tenant_reports();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].tenant_id, "firm-1");
    assert_eq!(all[1].tenant_id, "firm-2");

    let md = tracker.format_markdown_report();
    assert!(md.contains("firm-1"));
    assert!(md.contains("R0.003600"));
    assert!(md.contains("firm-2"));
    assert!(md.contains("R0.219600"));

    // JSON round-trip for AttributionSpendSummary.
    let json = serde_json::to_string(&report_1).expect("serialize");
    let decoded: AttributionSpendSummary = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, report_1);
}
