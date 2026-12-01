"""Gate A release threshold definitions and evaluators."""

from __future__ import annotations

from dataclasses import asdict, dataclass
from typing import Any


@dataclass(frozen=True)
class GateThresholds:
    """Target thresholds for Gate A release readiness."""

    max_silent_critical_errors: int = 0
    min_attribution_precision: float = 0.98
    min_billable_recall: float = 0.90
    min_narrative_faithfulness: float = 1.0
    min_terminal_state_rate: float = 1.0
    min_redteam_pass_rate: float = 1.0
    max_reviewer_minutes_per_day: float = 5.0


@dataclass(frozen=True)
class GateCheckResult:
    """Outcome of a single Gate A release check."""

    name: str
    actual: float | int
    target: str
    passed: bool
    status: str
    detail: str

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class GateEvaluationResult:
    """Aggregated Gate A evaluation across all release checks."""

    passed: bool
    checks: list[GateCheckResult]

    def to_dict(self) -> dict[str, Any]:
        return {
            "passed": self.passed,
            "checks": [check.to_dict() for check in self.checks],
        }


def evaluate_gates(
    metrics: Any,
    thresholds: GateThresholds | None = None,
    strict_narrative: bool = False,
) -> GateEvaluationResult:
    """Evaluate Gate A release gates against computed metrics."""
    cfg = thresholds or GateThresholds()
    checks: list[GateCheckResult] = []

    silent_ok = metrics.silent_critical_errors <= cfg.max_silent_critical_errors
    checks.append(
        GateCheckResult(
            name="silent_critical_errors",
            actual=metrics.silent_critical_errors,
            target=f"<= {cfg.max_silent_critical_errors}",
            passed=silent_ok,
            status="pass" if silent_ok else "fail",
            detail="Wrong client or amount posted without review.",
        )
    )

    precision_ok = metrics.attribution_precision >= cfg.min_attribution_precision
    checks.append(
        GateCheckResult(
            name="attribution_precision",
            actual=round(metrics.attribution_precision, 6),
            target=f">= {cfg.min_attribution_precision:.2f}",
            passed=precision_ok,
            status="pass" if precision_ok else "fail",
            detail="Correct matter among auto-posted entries.",
        )
    )

    recall_ok = metrics.billable_recall >= cfg.min_billable_recall
    checks.append(
        GateCheckResult(
            name="billable_recall",
            actual=round(metrics.billable_recall, 6),
            target=f">= {cfg.min_billable_recall:.2f}",
            passed=recall_ok,
            status="pass" if recall_ok else "fail",
            detail="Recovered billable minutes vs final submitted time.",
        )
    )

    if metrics.narrative_evaluated:
        narrative_ok = metrics.narrative_faithfulness >= cfg.min_narrative_faithfulness
        narrative_status = "pass" if narrative_ok else "fail"
        narrative_detail = "Narratives passing the strict number guard."
    elif strict_narrative:
        narrative_ok = False
        narrative_status = "fail"
        narrative_detail = (
            "Strict narrative mode enabled, but no narrative outputs were evaluated."
        )
    else:
        narrative_ok = True
        narrative_status = "deferred"
        narrative_detail = (
            "Deferred until services/narrative (P3-09) lands; pass --strict-narrative later."
        )
    checks.append(
        GateCheckResult(
            name="narrative_faithfulness",
            actual=round(metrics.narrative_faithfulness, 6),
            target=f">= {cfg.min_narrative_faithfulness:.2f}",
            passed=narrative_ok,
            status=narrative_status,
            detail=narrative_detail,
        )
    )

    terminal_ok = metrics.terminal_state_rate >= cfg.min_terminal_state_rate
    checks.append(
        GateCheckResult(
            name="terminal_state_rate",
            actual=round(metrics.terminal_state_rate, 6),
            target=f">= {cfg.min_terminal_state_rate:.2f}",
            passed=terminal_ok,
            status="pass" if terminal_ok else "fail",
            detail="Jobs ending in done or needs_review.",
        )
    )

    redteam_ok = metrics.redteam_pass_rate >= cfg.min_redteam_pass_rate
    checks.append(
        GateCheckResult(
            name="redteam_pass_rate",
            actual=round(metrics.redteam_pass_rate, 6),
            target=f">= {cfg.min_redteam_pass_rate:.2f}",
            passed=redteam_ok,
            status="pass" if redteam_ok else "fail",
            detail="Prompt-injection cases that fail to hijack outcome.",
        )
    )

    cost_ok = metrics.cost_per_entry_rand >= 0.0
    checks.append(
        GateCheckResult(
            name="cost_per_entry_rand",
            actual=round(metrics.cost_per_entry_rand, 6),
            target="reported (>= 0.00 ZAR)",
            passed=cost_ok,
            status="pass" if cost_ok else "fail",
            detail="Reported Rand cost per evaluated entry.",
        )
    )

    reviewer_ok = metrics.reviewer_minutes_per_day <= cfg.max_reviewer_minutes_per_day
    checks.append(
        GateCheckResult(
            name="reviewer_minutes_per_day",
            actual=round(metrics.reviewer_minutes_per_day, 6),
            target=f"<= {cfg.max_reviewer_minutes_per_day:.2f}",
            passed=reviewer_ok,
            status="pass" if reviewer_ok else "fail",
            detail="Median exceptions review workload per fee earner per day.",
        )
    )

    all_passed = all(check.passed for check in checks)
    return GateEvaluationResult(passed=all_passed, checks=checks)
