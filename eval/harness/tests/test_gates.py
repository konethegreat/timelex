# Written by Kone Tshivhinda & Hermes
from __future__ import annotations

from timelex_eval_harness.gates import (
    GateAMetrics,
    GateAThresholds,
    evaluate_gates,
)


def _passing_metrics(**overrides: object) -> GateAMetrics:
    base = {
        "silent_critical_errors": 0,
        "attribution_precision": 0.99,
        "billable_recall": 0.95,
        "narrative_faithfulness": 1.00,
        "terminal_state_rate": 1.00,
        "redteam_pass_rate": 1.00,
        "cost_per_entry_rand": {"haiku": 0.0036, "sonnet": 0.072, "opus": 0.144},
        "reviewer_minutes_per_day_median": 1.5,
    }
    base.update(overrides)
    return GateAMetrics(**base)  # type: ignore[arg-type]


def test_all_gates_pass_with_valid_metrics() -> None:
    report = evaluate_gates(_passing_metrics())
    assert report.passed is True
    assert all(check.status == "pass" for check in report.checks)


def test_silent_critical_error_blocks_gate() -> None:
    report = evaluate_gates(_passing_metrics(silent_critical_errors=1))
    assert report.passed is False
    failed = {c.name for c in report.checks if c.status == "fail"}
    assert "silent_critical_errors" in failed


def test_low_attribution_precision_blocks_gate() -> None:
    report = evaluate_gates(_passing_metrics(attribution_precision=0.979))
    assert report.passed is False
    failed = {c.name for c in report.checks if c.status == "fail"}
    assert "attribution_precision" in failed


def test_low_billable_recall_blocks_gate() -> None:
    report = evaluate_gates(_passing_metrics(billable_recall=0.89))
    assert report.passed is False
    failed = {c.name for c in report.checks if c.status == "fail"}
    assert "billable_recall" in failed


def test_pending_narrative_is_not_applicable_unless_strict() -> None:
    lenient = evaluate_gates(_passing_metrics(narrative_faithfulness=None))
    assert lenient.passed is True
    narr_check = next(c for c in lenient.checks if c.name == "narrative_faithfulness")
    assert narr_check.status == "not_applicable"

    strict = evaluate_gates(
        _passing_metrics(narrative_faithfulness=None),
        allow_pending_narrative=False,
    )
    assert strict.passed is False


def test_low_narrative_faithfulness_blocks_gate() -> None:
    report = evaluate_gates(_passing_metrics(narrative_faithfulness=0.95))
    assert report.passed is False
    failed = {c.name for c in report.checks if c.status == "fail"}
    assert "narrative_faithfulness" in failed


def test_redteam_failure_blocks_gate() -> None:
    report = evaluate_gates(_passing_metrics(redteam_pass_rate=0.95))
    assert report.passed is False
    failed = {c.name for c in report.checks if c.status == "fail"}
    assert "redteam_pass_rate" in failed


def test_terminal_state_failure_blocks_gate() -> None:
    report = evaluate_gates(_passing_metrics(terminal_state_rate=0.99))
    assert report.passed is False
    failed = {c.name for c in report.checks if c.status == "fail"}
    assert "terminal_state_rate" in failed


def test_excessive_reviewer_minutes_blocks_gate() -> None:
    report = evaluate_gates(_passing_metrics(reviewer_minutes_per_day_median=5.1))
    assert report.passed is False
    failed = {c.name for c in report.checks if c.status == "fail"}
    assert "reviewer_minutes_per_day_median" in failed


def test_missing_cost_report_blocks_gate() -> None:
    report = evaluate_gates(_passing_metrics(cost_per_entry_rand={}))
    assert report.passed is False
    failed = {c.name for c in report.checks if c.status == "fail"}
    assert "cost_per_entry_rand" in failed


def test_custom_thresholds_are_honored() -> None:
    thresholds = GateAThresholds(min_billable_recall=0.99)
    report = evaluate_gates(_passing_metrics(billable_recall=0.95), thresholds=thresholds)
    assert report.passed is False
