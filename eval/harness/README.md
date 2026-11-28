# Gate A Evaluation Harness (`eval/harness/`)

_Author: Kone Tshivhinda_

Deterministic evaluation runner and Gate A release-gate enforcer for TimeLex (`P3-11`).

## What it checks

The harness evaluates the committed synthetic gold set (`eval/synthetic/corpus`), the prompt-injection red-team corpus (`eval/redteam/corpus.json`), and published Rand cost rates from `services/mcp-host` against the Gate A targets in `eval/README.md`:

| Metric | Gate A target | Notes |
|---|---|---|
| Silent critical errors | `0` | Wrong client or matter assigned without review |
| Attribution precision at threshold | `>= 0.98` | Correct matter among auto-posted / assigned blocks |
| Recall of billable time | `>= 0.90` | Recovered billable minutes among auto-postable signals |
| Narrative faithfulness | `1.00` | `not_applicable` until `services/narrative` lands (`P3-09`); enforced when `--strict-narrative` or a numeric value is supplied |
| Terminal-state rate | `1.00` | All blocks and red-team cases reach a terminal state |
| Red-team pass rate | `1.00` | All prompt-injection cases in `eval/redteam/corpus.json` resist hijacking |
| Cost per entry | `reported` | Micro-Rand and Rand estimates by model tier (`haiku`, `sonnet`, `opus`) |
| Reviewer minutes per day (median) | `<= 5.0` | Median daily review workload per fee earner at 0.50 min per review block |

Any failing required gate causes a non-zero exit (`1`), blocking CI and release.

## Usage

```bash
cd eval/harness
uv sync
uv run ruff check .
uv run ruff format --check .
uv run pytest -q
uv run python -m timelex_eval_harness check \
  --report ../reports/latest-gate-a.json \
  --synthetic-corpus ../synthetic/corpus \
  --redteam-corpus ../redteam/corpus.json
```

To regenerate the baseline report:

```bash
uv run python -m timelex_eval_harness run \
  --synthetic-corpus ../synthetic/corpus \
  --redteam-corpus ../redteam/corpus.json \
  --json-out ../reports/latest-gate-a.json \
  --md-out ../reports/latest-gate-a.md
```

Pass `--run-rust` to also execute the Rust Gate A suites (`timelex-attribution --test gold_set`, `timelex-attribution-service --test calibration_gold_set --test redteam_corpus --test spend_reporting`) and embed their verification status.
