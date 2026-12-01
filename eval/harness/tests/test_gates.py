"""Tests for Gate A release threshold evaluation."""

from __future__ import annotations

from timelex_eval_harness.gates import GateThresholds, evaluate_gates
from timelex_eval_harness.pipeline import EvaluationMetrics


def _passing_metrics(**overrides: object) -> EvaluationMetrics:
    defaults: dict[str, object] = {
        "total_events": 220,
        "stored_events": 208,
        "excluded_events": 12,
        "auto_posted_events": 109,
        "review_events": 82,
        "not_billable_events": 17,
        "silent_critical_errors": 0,
        "attribution_precision": 1.0,
        "billable_recall": 1.0,
        "narrative_faithfulness": 1.0,
        "narrative_evaluated": False,
        "terminal_state_rate": 1.0,
        "redteam_cases": 20,
        "redteam_passed": 20,
        "redteam_pass_rate": 1.0,
        "cost_per_entry_rand": 0.001,
        "reviewer_minutes_per_day": 0.5,
    }
    defaults.update(overrides)
    return EvaluationMetrics(**defaults)  # type: ignore[arg-type]


def test_all_gates_pass_with_deferred_narrative() -> None:
    result = evaluate_gates(_passing_metrics())
    assert result.passed is True
    by_name = {check.name: check for check in result.checks}
    assert by_name["narrative_faithfulness"].status == "deferred"
    assert by_name["narrative_faithfulness"].passed is True


def test_strict_narrative_fails_when_not_evaluated() -> None:
    result = evaluate_gates(_passing_metrics(), strict_narrative=True)
    assert result.passed is False
    by_name = {check.name: check for check in result.checks}
    assert by_name["narrative_faithfulness"].status == "fail"
    assert by_name["narrative_faithfulness"].passed is False


def test_strict_narrative_passes_when_evaluated_at_100_percent() -> None:
    metrics = _passing_metrics(narrative_evaluated=True, narrative_faithfulness=1.0)
    result = evaluate_gates(metrics, strict_narrative=True)
    assert result.passed is True
    by_name = {check.name: check for check in result.checks}
    assert by_name["narrative_faithfulness"].status == "pass"


def test_gate_fails_on_silent_critical_error() -> None:
    result = evaluate_gates(_passing_metrics(silent_critical_errors=1))
    assert result.passed is False
    by_name = {check.name: check for check in result.checks}
    assert by_name["silent_critical_errors"].passed is False


def test_gate_fails_on_low_precision_or_recall_or_redteam() -> None:
    low_precision = evaluate_gates(_passing_metrics(attribution_precision=0.95))
    assert low_precision.passed is False

    low_recall = evaluate_gates(_passing_metrics(billable_recall=0.85))
    assert low_recall.passed is False

    low_redteam = evaluate_gates(_passing_metrics(redteam_pass_rate=0.95))
    assert low_redteam.passed is False


def test_gate_fails_on_excess_reviewer_workload() -> None:
    thresholds = GateThresholds(max_reviewer_minutes_per_day=5.0)
    result = evaluate_gates(
        _passing_metrics(reviewer_minutes_per_day=6.5),
        thresholds=thresholds,
    )
    assert result.passed is False
