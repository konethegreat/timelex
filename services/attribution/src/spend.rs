// Written by Kone Tshivhinda & Antigravity
//! Per-tenant Rand spend tracking and reporting for attribution model stages (P3-12).

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use timelex_mcp_host::{
    InMemorySpendMeter, MeterError, ModelProvider, Rand, RunPolicy, SpendMeter, TenantSpendReport,
};

use crate::model_stages::{attribute_with_models, Outcome, ReviewCause, StageInput};

/// Workflow name recorded in `mcp-host` spend metering for attribution model stages.
pub const ATTRIBUTION_WORKFLOW: &str = "attribution";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct TenantOutcomeCounts {
    blocks_evaluated: u64,
    proposed_count: u64,
    review_count: u64,
    no_candidates_count: u64,
}

impl TenantOutcomeCounts {
    fn record(&mut self, outcome: &Outcome) {
        self.blocks_evaluated = self.blocks_evaluated.saturating_add(1);
        match outcome {
            Outcome::Proposed { .. } => {
                self.proposed_count = self.proposed_count.saturating_add(1);
            }
            Outcome::Review { cause, .. } => {
                self.review_count = self.review_count.saturating_add(1);
                if *cause == ReviewCause::NoCandidates {
                    self.no_candidates_count = self.no_candidates_count.saturating_add(1);
                }
            }
        }
    }
}

/// Per-tenant attribution spend summary combining block outcomes and `mcp-host` Rand totals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttributionSpendSummary {
    pub tenant_id: String,
    pub blocks_evaluated: u64,
    pub proposed_count: u64,
    pub review_count: u64,
    pub no_candidates_count: u64,
    pub average_cost_per_block: Rand,
    pub spend: TenantSpendReport,
}

impl AttributionSpendSummary {
    /// Render a concise Markdown summary for this tenant's attribution spend.
    pub fn to_markdown(&self) -> String {
        format!(
            "### Attribution Spend: `{}`\n- Blocks evaluated: {} (proposed {}, review {}, no candidates {})\n- Average cost per block: {}\n{}",
            self.tenant_id,
            self.blocks_evaluated,
            self.proposed_count,
            self.review_count,
            self.no_candidates_count,
            self.average_cost_per_block,
            self.spend.to_markdown()
        )
    }
}

/// Tracks per-call Rand costs and attribution outcomes per tenant.
#[derive(Debug, Default)]
pub struct AttributionSpendTracker {
    meter: InMemorySpendMeter,
    outcomes_by_tenant: Mutex<BTreeMap<String, TenantOutcomeCounts>>,
}

impl AttributionSpendTracker {
    /// Create an empty attribution spend tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Access the underlying `mcp-host` spend meter.
    pub fn meter(&self) -> &InMemorySpendMeter {
        &self.meter
    }

    /// Run attribution model stages for `tenant_id` and record all call costs and block outcomes.
    pub async fn attribute_and_record(
        &self,
        provider: &dyn ModelProvider,
        policy: &RunPolicy,
        input: StageInput,
        tenant_id: &str,
        run_id: Option<&str>,
    ) -> Result<Outcome, MeterError> {
        let tenant = normalize_tenant_id(tenant_id)?;
        let outcome = attribute_with_models(provider, policy, input).await;
        self.record_outcome(&tenant, run_id, &outcome)?;
        Ok(outcome)
    }

    /// Record an already-completed [`Outcome`] for `tenant_id` and return the Rand spent.
    pub fn record_outcome(
        &self,
        tenant_id: &str,
        run_id: Option<&str>,
        outcome: &Outcome,
    ) -> Result<Rand, MeterError> {
        let tenant = normalize_tenant_id(tenant_id)?;
        let report = outcome.report();
        let recorded = self
            .meter
            .record_calls(&tenant, ATTRIBUTION_WORKFLOW, run_id, &report.calls)?;
        let mut guard = self
            .outcomes_by_tenant
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.entry(tenant).or_default().record(outcome);
        Ok(recorded)
    }

    /// Return the combined attribution and Rand spend summary for `tenant_id`.
    pub fn tenant_report(&self, tenant_id: &str) -> Result<AttributionSpendSummary, MeterError> {
        let tenant = normalize_tenant_id(tenant_id)?;
        let spend = self.meter.tenant_report(&tenant)?;
        let counts = {
            let guard = self
                .outcomes_by_tenant
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.get(&tenant).copied().unwrap_or_default()
        };
        Ok(build_summary(tenant, counts, spend))
    }

    /// Return per-tenant attribution spend summaries for all recorded tenants, sorted by tenant id.
    pub fn all_tenant_reports(&self) -> Vec<AttributionSpendSummary> {
        let counts_map = {
            let guard = self
                .outcomes_by_tenant
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.clone()
        };
        counts_map
            .into_iter()
            .map(|(tenant_id, counts)| {
                let spend = self
                    .meter
                    .tenant_report(&tenant_id)
                    .unwrap_or_else(|_| TenantSpendReport::empty(&tenant_id));
                build_summary(tenant_id, counts, spend)
            })
            .collect()
    }

    /// Render a Markdown table summarising attribution spend across all recorded tenants.
    pub fn format_markdown_report(&self) -> String {
        let reports = self.all_tenant_reports();
        let mut out = String::from(
            "| Tenant | Blocks | Proposed | Review | Calls | Total Spend | Avg / Block |\n|---|---:|---:|---:|---:|---:|---:|\n",
        );
        for report in &reports {
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} |\n",
                report.tenant_id,
                report.blocks_evaluated,
                report.proposed_count,
                report.review_count,
                report.spend.total_calls,
                report.spend.total_spent,
                report.average_cost_per_block
            ));
        }
        out
    }
}

fn build_summary(
    tenant_id: String,
    counts: TenantOutcomeCounts,
    spend: TenantSpendReport,
) -> AttributionSpendSummary {
    let avg_micros = spend
        .total_spent
        .micros()
        .checked_div(counts.blocks_evaluated)
        .unwrap_or(0);
    AttributionSpendSummary {
        tenant_id,
        blocks_evaluated: counts.blocks_evaluated,
        proposed_count: counts.proposed_count,
        review_count: counts.review_count,
        no_candidates_count: counts.no_candidates_count,
        average_cost_per_block: Rand::from_micros(avg_micros),
        spend,
    }
}

fn normalize_tenant_id(tenant_id: &str) -> Result<String, MeterError> {
    let trimmed = tenant_id.trim();
    if trimmed.is_empty() {
        Err(MeterError::EmptyTenantId)
    } else {
        Ok(trimmed.to_owned())
    }
}
