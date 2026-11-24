// Written by Kone Tshivhinda & Antigravity
//! P3-12: per-call Rand cost metering and per-tenant spend reporting in `mcp-host`.

use std::collections::VecDeque;
use std::sync::Mutex;

use async_trait::async_trait;
use timelex_mcp_host::{
    format_tenant_spend_markdown, run_metered, CallOutcome, Completion, CompletionRequest,
    InMemorySpendMeter, MeterError, MeterTarget, MeteredCall, ModelError, ModelProvider, ModelTier,
    PriceList, Rand, ReviewReason, RunInput, RunPolicy, SpendMeter, StopReason, TenantPolicy,
    TenantSpendReport, Terminal, Usage, Validator, Verdict,
};

struct Scripted {
    replies: Mutex<VecDeque<Result<Completion, ModelError>>>,
    calls: Mutex<usize>,
}

impl Scripted {
    fn new(replies: Vec<Result<Completion, ModelError>>) -> Self {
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
        self.replies
            .lock()
            .expect("replies lock")
            .pop_front()
            .expect("script ran out of replies")
    }
}

fn completion(input: u64, output: u64, cache_read: u64, cache_write: u64) -> Completion {
    Completion {
        text: "ok".into(),
        usage: Usage {
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: cache_read,
            cache_write_tokens: cache_write,
        },
        stop_reason: StopReason::EndTurn,
    }
}

fn input() -> RunInput {
    RunInput {
        system: "System".into(),
        prompt: "Prompt".into(),
        max_tokens: 256,
    }
}

fn policy(max_rand: Rand) -> RunPolicy {
    RunPolicy::for_tenant(TenantPolicy::default(), PriceList::published(), max_rand, 6)
}

struct EscalateOnce(Mutex<bool>);

impl Validator for EscalateOnce {
    fn inspect(&self, _: &Completion) -> Verdict {
        let mut escalated = self.0.lock().expect("validator lock");
        if !*escalated {
            *escalated = true;
            Verdict::Escalate
        } else {
            Verdict::Accept
        }
    }
}

fn accept(_: &Completion) -> Verdict {
    Verdict::Accept
}

#[tokio::test]
async fn run_metered_rejects_empty_tenant_or_workflow_before_calling_provider() {
    let provider = Scripted::new(vec![Ok(completion(1_000, 100, 0, 0))]);
    let meter = InMemorySpendMeter::new();

    let err = run_metered(
        &provider,
        &policy(Rand::from_micros(1_000_000)),
        input(),
        &accept,
        &meter,
        MeterTarget::new("   ", "attribution").with_run_id("run-1"),
    )
    .await
    .unwrap_err();
    assert_eq!(err, MeterError::EmptyTenantId);
    assert_eq!(provider.call_count(), 0);

    let err = run_metered(
        &provider,
        &policy(Rand::from_micros(1_000_000)),
        input(),
        &accept,
        &meter,
        MeterTarget::new("firm-a", "").with_run_id("run-1"),
    )
    .await
    .unwrap_err();
    assert_eq!(err, MeterError::EmptyWorkflow);
    assert_eq!(provider.call_count(), 0);
}

#[tokio::test]
async fn per_call_costs_and_escalations_are_metered_per_tenant() {
    let meter = InMemorySpendMeter::new();

    // Firm A: Haiku unavailable (R0), Sonnet escalates (1000 in, 200 out -> R0.072000),
    // wait: unavailable skips Haiku to Sonnet, then EscalateOnce escalates Sonnet -> Opus!
    // Sonnet: 1000 * R36/M + 200 * R180/M = 36_000 + 36_000 = 72_000 micro-rand.
    // Opus:   500 * R72/M + 100 * R360/M = 36_000 + 36_000 = 72_000 micro-rand.
    let provider_a = Scripted::new(vec![
        Err(ModelError::ModelUnavailable),
        Ok(completion(1_000, 200, 0, 0)),
        Ok(completion(500, 100, 0, 0)),
    ]);
    let report_a = run_metered(
        &provider_a,
        &policy(Rand::from_micros(1_000_000)),
        input(),
        &EscalateOnce(Mutex::new(false)),
        &meter,
        MeterTarget::new("firm-a", "attribution").with_run_id("run-a1"),
    )
    .await
    .expect("firm-a run");
    assert!(matches!(report_a.terminal, Terminal::Done { .. }));
    assert_eq!(report_a.spent, Rand::from_micros(144_000));

    // Firm B: single Haiku call with cache tokens.
    // 2000 in (3600) + 400 out (3600) + 10000 cache_read (1800) + 1000 cache_write (2250) = 11_250 micro-rand.
    let provider_b = Scripted::new(vec![Ok(completion(2_000, 400, 10_000, 1_000))]);
    let report_b = run_metered(
        &provider_b,
        &policy(Rand::from_micros(1_000_000)),
        input(),
        &accept,
        &meter,
        MeterTarget::new("firm-b", "narrative").with_run_id("run-b1"),
    )
    .await
    .expect("firm-b run");
    assert_eq!(report_b.spent, Rand::from_micros(11_250));

    let calls_a = meter.calls_for_tenant("firm-a").expect("firm-a calls");
    assert_eq!(calls_a.len(), 3);
    assert_eq!(calls_a[0].outcome, CallOutcome::Unavailable);
    assert_eq!(calls_a[0].cost, Rand::ZERO);
    assert_eq!(calls_a[1].tier, ModelTier::Sonnet);
    assert_eq!(calls_a[1].cost, Rand::from_micros(72_000));
    assert_eq!(calls_a[2].tier, ModelTier::Opus);
    assert_eq!(calls_a[2].cost, Rand::from_micros(72_000));
    assert_eq!(calls_a[2].run_id.as_deref(), Some("run-a1"));

    let summary_a = meter.tenant_report("firm-a").expect("firm-a report");
    assert_eq!(summary_a.total_calls, 3);
    assert_eq!(summary_a.completed_calls, 2);
    assert_eq!(summary_a.total_input_tokens, 1_500);
    assert_eq!(summary_a.total_output_tokens, 300);
    assert_eq!(summary_a.total_spent, Rand::from_micros(144_000));
    assert_eq!(summary_a.by_tier[&ModelTier::Haiku].failed_calls, 1);
    assert_eq!(
        summary_a.by_tier[&ModelTier::Sonnet].spent,
        Rand::from_micros(72_000)
    );
    assert_eq!(
        summary_a.by_tier[&ModelTier::Opus].spent,
        Rand::from_micros(72_000)
    );
    assert_eq!(
        summary_a.by_workflow["attribution"].spent,
        Rand::from_micros(144_000)
    );

    let summary_b = meter.tenant_report("firm-b").expect("firm-b report");
    assert_eq!(summary_b.total_calls, 1);
    assert_eq!(summary_b.total_cache_read_tokens, 10_000);
    assert_eq!(summary_b.total_cache_write_tokens, 1_000);
    assert_eq!(summary_b.total_spent, Rand::from_micros(11_250));

    let all = meter.all_tenant_reports();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].tenant_id, "firm-a");
    assert_eq!(all[1].tenant_id, "firm-b");

    let md = format_tenant_spend_markdown(&all);
    assert!(md.contains("firm-a"));
    assert!(md.contains("R0.144000"));
    assert!(md.contains("firm-b"));
    assert!(md.contains("R0.011250"));

    // JSON round-trip check for TenantSpendReport and MeteredCall.
    let json = serde_json::to_string(&summary_a).expect("serialize");
    let decoded: TenantSpendReport = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, summary_a);

    let call_json = serde_json::to_string(&calls_a[1]).expect("serialize call");
    let call_decoded: MeteredCall = serde_json::from_str(&call_json).expect("deserialize call");
    assert_eq!(call_decoded, calls_a[1]);
}

#[tokio::test]
async fn budget_exceeded_call_is_still_metered() {
    let meter = InMemorySpendMeter::new();
    // Haiku 2000 in + 400 out = R0.007200 > R0.005000 cap.
    let provider = Scripted::new(vec![Ok(completion(2_000, 400, 0, 0))]);
    let report = run_metered(
        &provider,
        &policy(Rand::from_micros(5_000)),
        input(),
        &accept,
        &meter,
        MeterTarget::new("firm-capped", "attribution"),
    )
    .await
    .expect("capped run");

    assert_eq!(
        report.terminal,
        Terminal::NeedsReview {
            reason: ReviewReason::BudgetExceeded
        }
    );
    let tenant = meter.tenant_report("firm-capped").expect("tenant report");
    assert_eq!(tenant.total_calls, 1);
    assert_eq!(tenant.total_spent, Rand::from_micros(7_200));
}
