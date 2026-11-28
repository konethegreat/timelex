# Written by Kone Tshivhinda & Hermes
"""CLI entrypoint for the Gate A evaluation harness."""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

from timelex_eval_harness.evaluator import evaluate_gate_a


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="timelex_eval_harness",
        description="Run or verify Gate A evaluation checks for TimeLex.",
    )
    subparsers = parser.add_subparsers(dest="command", required=True)

    run_cmd = subparsers.add_parser(
        "run",
        help="Evaluate corpora and enforce Gate A.",
    )
    run_cmd.add_argument("--synthetic-corpus", type=Path, required=True)
    run_cmd.add_argument("--redteam-corpus", type=Path, required=True)
    run_cmd.add_argument("--json-out", type=Path, default=None)
    run_cmd.add_argument("--md-out", type=Path, default=None)
    run_cmd.add_argument("--strict-narrative", action="store_true")
    run_cmd.add_argument("--run-rust", action="store_true")

    check_cmd = subparsers.add_parser(
        "check",
        help="Verify Gate A passes and matches a committed baseline JSON report.",
    )
    check_cmd.add_argument("--report", type=Path, required=True)
    check_cmd.add_argument("--synthetic-corpus", type=Path, required=True)
    check_cmd.add_argument("--redteam-corpus", type=Path, required=True)
    check_cmd.add_argument("--strict-narrative", action="store_true")

    return parser


def main(argv: list[str] | None = None) -> int:
    parser = _build_parser()
    args = parser.parse_args(argv)

    report = evaluate_gate_a(
        args.synthetic_corpus,
        args.redteam_corpus,
        strict_narrative=args.strict_narrative,
        run_rust=getattr(args, "run_rust", False),
    )
    payload = report.to_dict()

    if args.command == "run":
        if args.json_out is not None:
            args.json_out.parent.mkdir(parents=True, exist_ok=True)
            args.json_out.write_text(
                json.dumps(payload, indent=2, sort_keys=True) + "\n",
                encoding="utf-8",
            )
        if args.md_out is not None:
            args.md_out.parent.mkdir(parents=True, exist_ok=True)
            args.md_out.write_text(report.to_markdown(), encoding="utf-8")
        print(report.to_markdown())
        return 0 if report.passed else 1

    if args.command == "check":
        if not report.passed:
            print(report.to_markdown(), file=sys.stderr)
            return 1
        if not args.report.is_file():
            print(f"missing baseline report: {args.report}", file=sys.stderr)
            return 1
        committed = json.loads(args.report.read_text(encoding="utf-8"))
        if committed != payload:
            print(
                f"baseline report drift detected at {args.report}",
                file=sys.stderr,
            )
            return 1
        print("Gate A check passed with zero drift.")
        return 0

    return 2


if __name__ == "__main__":
    raise SystemExit(main())
