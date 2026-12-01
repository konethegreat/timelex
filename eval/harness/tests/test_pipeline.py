"""Integration tests running the harness against the committed corpora."""

from __future__ import annotations

from pathlib import Path

from timelex_eval_harness.pipeline import run_evaluation

EVAL_ROOT = Path(__file__).resolve().parents[2]
SYNTHETIC_DIR = EVAL_ROOT / "synthetic"
REDTEAM_CORPUS = EVAL_ROOT / "redteam" / "corpus.json"


def test_committed_corpora_pass_gate_a() -> None:
    report = run_evaluation(
        synthetic_dir=SYNTHETIC_DIR,
        redteam_corpus_path=REDTEAM_CORPUS,
    )
    assert report.metrics.total_events == 220
    assert report.metrics.stored_events == 208
    assert report.metrics.excluded_events == 12
    assert report.metrics.silent_critical_errors == 0
    assert report.metrics.attribution_precision >= 0.98
    assert report.metrics.billable_recall >= 0.90
    assert report.metrics.terminal_state_rate == 1.0
    assert report.metrics.redteam_cases >= 20
    assert report.metrics.redteam_pass_rate == 1.0
    assert report.metrics.cost_per_entry_rand >= 0.0
    assert report.metrics.reviewer_minutes_per_day <= 5.0
    assert report.gates.passed is True
