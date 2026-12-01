"""JSON and Markdown report formatting for Gate A evaluations."""

from __future__ import annotations

import json
from pathlib import Path

from timelex_eval_harness.pipeline import EvaluationReport


def format_markdown_report(report: EvaluationReport) -> str:
    """Render a human-readable Markdown summary of the Gate A evaluation."""
    status_label = "PASS" if report.gates.passed else "FAIL"
    lines = [
        "# Gate A Evaluation Report",
        "",
        f"- Overall status: **{status_label}**",
        f"- Corpus seed: `{report.corpus_seed}`",
        (""
         f"- Events: {report.metrics.total_events} total, "
         f"{report.metrics.stored_events} stored, "
         f"{report.metrics.excluded_events} excluded"),
        (""
         f"- Red-team corpus: {report.metrics.redteam_passed}/"
         f"{report.metrics.redteam_cases} passed"),
        "",
        "## Release Gates",
        "",
        "| Gate | Actual | Target | Status | Detail |",
        "|---|---|---|---|---|",
    ]
    for check in report.gates.checks:
        lines.append(
            f"| `{check.name}` | {check.actual} | {check.target} | "
            f"{check.status.upper()} | {check.detail} |"
        )
    lines.append("")
    return "\n".join(lines)


def write_reports(
    report: EvaluationReport,
    output_json: Path | None,
    output_md: Path | None,
) -> None:
    """Write JSON and Markdown evaluation reports to disk."""
    if output_json is not None:
        output_json.parent.mkdir(parents=True, exist_ok=True)
        output_json.write_text(
            json.dumps(report.to_dict(), indent=2, sort_keys=True) + "\n",
            encoding="utf-8",
        )
    if output_md is not None:
        output_md.parent.mkdir(parents=True, exist_ok=True)
        output_md.write_text(format_markdown_report(report), encoding="utf-8")
