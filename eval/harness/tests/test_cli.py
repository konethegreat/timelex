"""CLI tests for timelex_eval_harness."""

from __future__ import annotations

import json
from pathlib import Path

from timelex_eval_harness.cli import main

EVAL_ROOT = Path(__file__).resolve().parents[2]
SYNTHETIC_DIR = EVAL_ROOT / "synthetic"
REDTEAM_CORPUS = EVAL_ROOT / "redteam" / "corpus.json"


def test_cli_evaluate_writes_reports_and_returns_zero(tmp_path: Path) -> None:
    out_json = tmp_path / "gate-a.json"
    out_md = tmp_path / "gate-a.md"
    exit_code = main(
        [
            "evaluate",
            "--synthetic-dir",
            str(SYNTHETIC_DIR),
            "--redteam-corpus",
            str(REDTEAM_CORPUS),
            "--output-json",
            str(out_json),
            "--output-md",
            str(out_md),
            "--fail-on-regression",
        ]
    )
    assert exit_code == 0
    assert out_json.is_file()
    assert out_md.is_file()

    payload = json.loads(out_json.read_text(encoding="utf-8"))
    assert payload["gates"]["passed"] is True
    assert payload["metrics"]["silent_critical_errors"] == 0
    assert "# Gate A Evaluation Report" in out_md.read_text(encoding="utf-8")


def test_cli_strict_narrative_fails_on_regression(tmp_path: Path) -> None:
    exit_code = main(
        [
            "evaluate",
            "--synthetic-dir",
            str(SYNTHETIC_DIR),
            "--redteam-corpus",
            str(REDTEAM_CORPUS),
            "--no-write",
            "--strict-narrative",
            "--fail-on-regression",
        ]
    )
    assert exit_code == 1
