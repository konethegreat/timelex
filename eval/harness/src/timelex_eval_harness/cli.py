"""Command-line interface for the Gate A evaluation harness."""

from __future__ import annotations

import argparse
from pathlib import Path
import sys
from typing import Sequence

from timelex_eval_harness.pipeline import run_evaluation
from timelex_eval_harness.report import format_markdown_report, write_reports


def _default_eval_root() -> Path:
    return Path(__file__).resolve().parents[3]


def build_parser() -> argparse.ArgumentParser:
    eval_root = _default_eval_root()
    parser = argparse.ArgumentParser(
        prog="timelex_eval_harness",
        description="Run Gate A evaluation checks against the synthetic and red-team corpora.",
    )
    subparsers = parser.add_subparsers(dest="command", required=True)

    eval_cmd = subparsers.add_parser("evaluate", help="Evaluate Gate A release gates.")
    eval_cmd.add_argument(
        "--synthetic-dir",
        type=Path,
        default=eval_root / "synthetic",
        help="Path to eval/synthetic or its corpus directory.",
    )
    eval_cmd.add_argument(
        "--redteam-corpus",
        type=Path,
        default=eval_root / "redteam" / "corpus.json",
        help="Path to eval/redteam/corpus.json.",
    )
    eval_cmd.add_argument(
        "--output-json",
        type=Path,
        default=eval_root / "reports" / "latest-gate-a.json",
        help="Destination path for the JSON report.",
    )
    eval_cmd.add_argument(
        "--output-md",
        type=Path,
        default=eval_root / "reports" / "latest-gate-a.md",
        help="Destination path for the Markdown report.",
    )
    eval_cmd.add_argument(
        "--no-write",
        action="store_true",
        help="Do not write report files to disk.",
    )
    eval_cmd.add_argument(
        "--strict-narrative",
        action="store_true",
        help="Require evaluated narrative faithfulness instead of deferring.",
    )
    eval_cmd.add_argument(
        "--fail-on-regression",
        action="store_true",
        help="Exit with code 1 if any Gate A release check fails.",
    )
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)

    if args.command == "evaluate":
        report = run_evaluation(
            synthetic_dir=args.synthetic_dir,
            redteam_corpus_path=args.redteam_corpus,
            strict_narrative=args.strict_narrative,
        )
        if not args.no_write:
            write_reports(report, args.output_json, args.output_md)
        print(format_markdown_report(report))
        if args.fail_on_regression and not report.gates.passed:
            return 1
        return 0

    return 2


if __name__ == "__main__":
    sys.exit(main())
