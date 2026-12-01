# Gate A Evaluation Harness (`eval/harness/`)

Python evaluation runner for Gate A release readiness (`P3-11`).

## Purpose

Loads the synthetic gold-set corpus (`eval/synthetic/corpus/`) and the prompt-injection red-team corpus (`eval/redteam/corpus.json`), evaluates attribution safety, precision, billable recall, terminal-state rate, red-team pass rate, Rand cost per entry, and reviewer workload, and checks every Gate A release threshold.

## Usage

```bash
cd eval/harness
uv sync
uv run ruff check .
uv run ruff format --check .
uv run pytest -q
uv run python -m timelex_eval_harness evaluate --fail-on-regression
```

By default, `evaluate` writes JSON and Markdown reports to `eval/reports/latest-gate-a.json` and `eval/reports/latest-gate-a.md`.

Narrative faithfulness is marked `deferred` until `services/narrative` (`P3-09`) lands; pass `--strict-narrative` once narrative outputs are evaluated.
