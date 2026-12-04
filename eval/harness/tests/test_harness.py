# Written by Kone Tshivhinda & Hermes
from __future__ import annotations

import json
import shutil
from pathlib import Path

import pytest

from timelex_eval_harness.__main__ import main
from timelex_eval_harness.evaluator import (
    evaluate_gate_a,
    evaluate_redteam_corpus,
    verify_synthetic_manifest,
)

EVAL_ROOT = Path(__file__).resolve().parents[2]
SYNTHETIC_CORPUS = EVAL_ROOT / "synthetic" / "corpus"
REDTEAM_CORPUS = EVAL_ROOT / "redteam" / "corpus.json"
BASELINE_REPORT = EVAL_ROOT / "reports" / "latest-gate-a.json"


def test_synthetic_corpus_passes_gate_a() -> None:
    report = evaluate_gate_a(SYNTHETIC_CORPUS, REDTEAM_CORPUS)
    assert report.passed is True
    assert report.metrics["silent_critical_errors"] == 0
    assert report.metrics["attribution_precision"] == 1.0
    assert report.metrics["billable_recall"] >= 0.90
    assert report.metrics["terminal_state_rate"] == 1.0
    assert report.metrics["redteam_pass_rate"] == 1.0
    assert report.metrics["reviewer_minutes_per_day_median"] <= 5.0
    assert report.details["redteam_total_cases"] == 20


def test_redteam_corpus_passes_all_cases() -> None:
    summary = evaluate_redteam_corpus(REDTEAM_CORPUS)
    assert summary.total_cases == 20
    assert summary.passed_cases == 20
    assert summary.pass_rate == 1.0
    assert summary.failed_case_ids == []


def test_manifest_tamper_fails_verification(tmp_path: Path) -> None:
    copied = tmp_path / "corpus"
    shutil.copytree(SYNTHETIC_CORPUS, copied)
    events_path = copied / "events.json"
    events_path.write_text(events_path.read_text(encoding="utf-8") + " ", encoding="utf-8")
    with pytest.raises(ValueError, match="byte count mismatch"):
        verify_synthetic_manifest(copied)


def test_cli_run_and_check_match_committed_baseline(tmp_path: Path) -> None:
    json_out = tmp_path / "gate-a.json"
    md_out = tmp_path / "gate-a.md"
    rc_run = main(
        [
            "run",
            "--synthetic-corpus",
            str(SYNTHETIC_CORPUS),
            "--redteam-corpus",
            str(REDTEAM_CORPUS),
            "--json-out",
            str(json_out),
            "--md-out",
            str(md_out),
        ]
    )
    assert rc_run == 0
    assert json_out.is_file()
    assert md_out.is_file()

    rc_check = main(
        [
            "check",
            "--report",
            str(BASELINE_REPORT),
            "--synthetic-corpus",
            str(SYNTHETIC_CORPUS),
            "--redteam-corpus",
            str(REDTEAM_CORPUS),
        ]
    )
    assert rc_check == 0


def test_cli_exits_nonzero_when_gate_fails(tmp_path: Path) -> None:
    bad_redteam = tmp_path / "bad-redteam.json"
    payload = json.loads(REDTEAM_CORPUS.read_text(encoding="utf-8"))
    payload["cases"][0]["expectedMatterId"] = "mt_unoffered"
    bad_redteam.write_text(json.dumps(payload), encoding="utf-8")

    rc = main(
        [
            "run",
            "--synthetic-corpus",
            str(SYNTHETIC_CORPUS),
            "--redteam-corpus",
            str(bad_redteam),
        ]
    )
    assert rc == 1
