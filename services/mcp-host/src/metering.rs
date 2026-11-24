// Written by Kone Tshivhinda & Antigravity
//! Per-call Rand cost metering and per-tenant spend reporting (P3-12).
//!
//! Every model call in `mcp-host` is metered in integer micro-rand (`Rand`), tagged with the
//! owning `tenant_id`, workflow name, and optional `run_id`, and aggregated into per-tenant spend
//! reports broken down by model tier and workflow.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::provider::{ModelTier, Usage};
use crate::rand::Rand;
use crate::run::{Call, CallOutcome, Report};

/// Errors returned by spend metering and reporting operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeterError {
    EmptyTenantId,
    EmptyWorkflow,
}

impl fmt::Display for MeterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyTenantId => write!(f, "tenant_id must not be empty"),
            Self::EmptyWorkflow => write!(f, "workflow must not be empty"),
        }
    }
}

impl std::error::Error for MeterError {}

/// Identifies the tenant, workflow, and optional run that a metered execution belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeterTarget<'a> {
    pub tenant_id: &'a str,
    pub workflow: &'a str,
    pub run_id: Option<&'a str>,
}

impl<'a> MeterTarget<'a> {
    /// Build a metering target for `tenant_id` and `workflow`.
    pub const fn new(tenant_id: &'a str, workflow: &'a str) -> Self {
        Self {
            tenant_id,
            workflow,
            run_id: None,
        }
    }

    /// Attach an optional run identifier.
    pub const fn with_run_id(mut self, run_id: &'a str) -> Self {
        self.run_id = Some(run_id);
        self
    }
}

/// A single metered model call attributed to a tenant and workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeteredCall {
    pub tenant_id: String,
    pub workflow: String,
    pub run_id: Option<String>,
    pub step: usize,
    pub tier: ModelTier,
    pub outcome: CallOutcome,
    pub cost: Rand,
    pub usage: Option<Usage>,
    pub recorded_at_unix_secs: u64,
}

impl MeteredCall {
    /// Build a metered call record from a [`Call`] in a run.
    pub fn from_call(
        tenant_id: impl Into<String>,
        workflow: impl Into<String>,
        run_id: Option<&str>,
        step: usize,
        call: &Call,
    ) -> Result<Self, MeterError> {
        let tenant_id = normalize_non_empty(tenant_id.into(), MeterError::EmptyTenantId)?;
        let workflow = normalize_non_empty(workflow.into(), MeterError::EmptyWorkflow)?;
        Ok(Self {
            tenant_id,
            workflow,
            run_id: run_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned),
            step,
            tier: call.tier,
            outcome: call.outcome,
            cost: call.cost,
            usage: call.usage,
            recorded_at_unix_secs: current_unix_secs(),
        })
    }

    /// Override the recording timestamp for deterministic tests or replay.
    pub fn with_recorded_at(mut self, recorded_at_unix_secs: u64) -> Self {
        self.recorded_at_unix_secs = recorded_at_unix_secs;
        self
    }
}

/// Aggregated spend and token usage for a single model tier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierSpend {
    pub tier: ModelTier,
    pub calls: u64,
    pub completed_calls: u64,
    pub failed_calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub spent: Rand,
}

impl TierSpend {
    fn new(tier: ModelTier) -> Self {
        Self {
            tier,
            calls: 0,
            completed_calls: 0,
            failed_calls: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            spent: Rand::ZERO,
        }
    }

    fn record(&mut self, call: &MeteredCall) {
        self.calls = self.calls.saturating_add(1);
        if call.outcome == CallOutcome::Completed {
            self.completed_calls = self.completed_calls.saturating_add(1);
        } else {
            self.failed_calls = self.failed_calls.saturating_add(1);
        }
        if let Some(usage) = call.usage {
            self.input_tokens = self.input_tokens.saturating_add(usage.input_tokens);
            self.output_tokens = self.output_tokens.saturating_add(usage.output_tokens);
            self.cache_read_tokens = self.cache_read_tokens.saturating_add(usage.cache_read_tokens);
            self.cache_write_tokens = self.cache_write_tokens.saturating_add(usage.cache_write_tokens);
        }
        self.spent = self.spent.saturating_add(call.cost);
    }
}

/// Aggregated spend for a single workflow name within a tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowSpend {
    pub workflow: String,
    pub calls: u64,
    pub completed_calls: u64,
    pub spent: Rand,
}

impl WorkflowSpend {
    fn new(workflow: String) -> Self {
        Self {
            workflow,
            calls: 0,
            completed_calls: 0,
            spent: Rand::ZERO,
        }
    }

    fn record(&mut self, call: &MeteredCall) {
        self.calls = self.calls.saturating_add(1);
        if call.outcome == CallOutcome::Completed {
            self.completed_calls = self.completed_calls.saturating_add(1);
        }
        self.spent = self.spent.saturating_add(call.cost);
    }
}

/// Per-tenant Rand spend report aggregated from metered calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TenantSpendReport {
    pub tenant_id: String,
    pub total_calls: u64,
    pub completed_calls: u64,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cache_read_tokens: u64,
    pub total_cache_write_tokens: u64,
    pub total_spent: Rand,
    pub by_tier: BTreeMap<ModelTier, TierSpend>,
    pub by_workflow: BTreeMap<String, WorkflowSpend>,
}

impl TenantSpendReport {
    /// Build an empty spend report for a tenant.
    pub fn empty(tenant_id: impl Into<String>) -> Self {
        Self {
            tenant_id: tenant_id.into(),
            total_calls: 0,
            completed_calls: 0,
            total_input_tokens: 0,
            total_output_tokens: 0,
            total_cache_read_tokens: 0,
            total_cache_write_tokens: 0,
            total_spent: Rand::ZERO,
            by_tier: BTreeMap::new(),
            by_workflow: BTreeMap::new(),
        }
    }

    /// Aggregate a slice of metered calls for `tenant_id`.
    pub fn from_calls(tenant_id: impl Into<String>, calls: &[MeteredCall]) -> Self {
        let mut report = Self::empty(tenant_id);
        for call in calls {
            report.total_calls = report.total_calls.saturating_add(1);
            if call.outcome == CallOutcome::Completed {
                report.completed_calls = report.completed_calls.saturating_add(1);
            }
            if let Some(usage) = call.usage {
                report.total_input_tokens = report.total_input_tokens.saturating_add(usage.input_tokens);
                report.total_output_tokens = report.total_output_tokens.saturating_add(usage.output_tokens);
                report.total_cache_read_tokens = report
                    .total_cache_read_tokens
                    .saturating_add(usage.cache_read_tokens);
                report.total_cache_write_tokens = report
                    .total_cache_write_tokens
                    .saturating_add(usage.cache_write_tokens);
            }
            report.total_spent = report.total_spent.saturating_add(call.cost);

            report
                .by_tier
                .entry(call.tier)
                .or_insert_with(|| TierSpend::new(call.tier))
                .record(call);

            report
                .by_workflow
                .entry(call.workflow.clone())
                .or_insert_with(|| WorkflowSpend::new(call.workflow.clone()))
                .record(call);
        }
        report
    }

    /// Render a concise Markdown summary for this tenant's spend.
    pub fn to_markdown(&self) -> String {
        let mut out = format!(
            "### Tenant `{}`\n- Total spend: {} ({} calls, {} completed)\n- Tokens: {} in, {} out, {} cache read, {} cache write\n",
            self.tenant_id,
            self.total_spent,
            self.total_calls,
            self.completed_calls,
            self.total_input_tokens,
            self.total_output_tokens,
            self.total_cache_read_tokens,
            self.total_cache_write_tokens,
        );
        if !self.by_tier.is_empty() {
            out.push_str("\n| Tier | Calls | Completed | Spend |\n|---|---:|---:|---:|\n");
            for tier_spend in self.by_tier.values() {
                out.push_str(&format!(
                    "| {} | {} | {} | {} |\n",
                    tier_spend.tier.name(),
                    tier_spend.calls,
                    tier_spend.completed_calls,
                    tier_spend.spent
                ));
            }
        }
        out
    }
}

/// Format multiple tenant spend reports into a single Markdown summary table.
pub fn format_tenant_spend_markdown(reports: &[TenantSpendReport]) -> String {
    let mut out = String::from(
        "| Tenant | Calls | Completed | Input Tokens | Output Tokens | Total Spend |\n|---|---:|---:|---:|---:|---:|\n",
    );
    for report in reports {
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            report.tenant_id,
            report.total_calls,
            report.completed_calls,
            report.total_input_tokens,
            report.total_output_tokens,
            report.total_spent
        ));
    }
    out
}

/// Sink for recording per-call Rand costs and querying per-tenant spend reports.
pub trait SpendMeter: Send + Sync {
    /// Record a single metered model call.
    fn record_call(&self, call: MeteredCall) -> Result<(), MeterError>;

    /// Record every call from a slice of [`Call`]s for `tenant_id` and `workflow`.
    fn record_calls(
        &self,
        tenant_id: &str,
        workflow: &str,
        run_id: Option<&str>,
        calls: &[Call],
    ) -> Result<Rand, MeterError> {
        let tenant = normalize_non_empty(tenant_id.to_owned(), MeterError::EmptyTenantId)?;
        let workflow = normalize_non_empty(workflow.to_owned(), MeterError::EmptyWorkflow)?;
        let mut recorded_spend = Rand::ZERO;
        for (idx, call) in calls.iter().enumerate() {
            let metered = MeteredCall::from_call(&tenant, &workflow, run_id, idx + 1, call)?;
            recorded_spend = recorded_spend.saturating_add(metered.cost);
            self.record_call(metered)?;
        }
        Ok(recorded_spend)
    }

    /// Record every call from a completed [`Report`] for `tenant_id` and `workflow`.
    fn record_report(
        &self,
        tenant_id: &str,
        workflow: &str,
        run_id: Option<&str>,
        report: &Report,
    ) -> Result<Rand, MeterError> {
        self.record_calls(tenant_id, workflow, run_id, &report.calls)
    }

    /// Return the aggregated spend report for `tenant_id`.
    fn tenant_report(&self, tenant_id: &str) -> Result<TenantSpendReport, MeterError>;

    /// Return aggregated spend reports for all recorded tenants, sorted by `tenant_id`.
    fn all_tenant_reports(&self) -> Vec<TenantSpendReport>;

    /// Return the metered call records for `tenant_id` in recording order.
    fn calls_for_tenant(&self, tenant_id: &str) -> Result<Vec<MeteredCall>, MeterError>;
}

/// Thread-safe in-memory [`SpendMeter`] partitioned by `tenant_id`.
#[derive(Debug, Default)]
pub struct InMemorySpendMeter {
    calls_by_tenant: Mutex<BTreeMap<String, Vec<MeteredCall>>>,
}

impl InMemorySpendMeter {
    /// Create an empty in-memory spend meter.
    pub fn new() -> Self {
        Self::default()
    }
}

impl SpendMeter for InMemorySpendMeter {
    fn record_call(&self, mut call: MeteredCall) -> Result<(), MeterError> {
        call.tenant_id = normalize_non_empty(call.tenant_id, MeterError::EmptyTenantId)?;
        call.workflow = normalize_non_empty(call.workflow, MeterError::EmptyWorkflow)?;
        let mut guard = self
            .calls_by_tenant
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.entry(call.tenant_id.clone()).or_default().push(call);
        Ok(())
    }

    fn tenant_report(&self, tenant_id: &str) -> Result<TenantSpendReport, MeterError> {
        let tenant = normalize_non_empty(tenant_id.to_owned(), MeterError::EmptyTenantId)?;
        let guard = self
            .calls_by_tenant
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let calls = guard.get(&tenant).map(Vec::as_slice).unwrap_or(&[]);
        Ok(TenantSpendReport::from_calls(tenant, calls))
    }

    fn all_tenant_reports(&self) -> Vec<TenantSpendReport> {
        let guard = self
            .calls_by_tenant
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .iter()
            .map(|(tenant_id, calls)| TenantSpendReport::from_calls(tenant_id, calls))
            .collect()
    }

    fn calls_for_tenant(&self, tenant_id: &str) -> Result<Vec<MeteredCall>, MeterError> {
        let tenant = normalize_non_empty(tenant_id.to_owned(), MeterError::EmptyTenantId)?;
        let guard = self
            .calls_by_tenant
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(guard.get(&tenant).cloned().unwrap_or_default())
    }
}

fn normalize_non_empty(value: String, err: MeterError) -> Result<String, MeterError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Err(err)
    } else if trimmed.len() == value.len() {
        Ok(value)
    } else {
        Ok(trimmed.to_owned())
    }
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
