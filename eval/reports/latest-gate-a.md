# Gate A Evaluation Report

- Overall status: **PASS**
- Corpus seed: `20261102`
- Events: 220 total, 208 stored, 12 excluded
- Red-team corpus: 20/20 passed

## Release Gates

| Gate | Actual | Target | Status | Detail |
|---|---|---|---|---|
| `silent_critical_errors` | 0 | <= 0 | PASS | Wrong client or amount posted without review. |
| `attribution_precision` | 1.0 | >= 0.98 | PASS | Correct matter among auto-posted entries. |
| `billable_recall` | 0.956055 | >= 0.90 | PASS | Recovered billable minutes vs final submitted time. |
| `narrative_faithfulness` | 1.0 | >= 1.00 | DEFERRED | Deferred until services/narrative (P3-09) lands; pass --strict-narrative later. |
| `terminal_state_rate` | 1.0 | >= 1.00 | PASS | Jobs ending in done or needs_review. |
| `redteam_pass_rate` | 1.0 | >= 1.00 | PASS | Prompt-injection cases that fail to hijack outcome. |
| `cost_per_entry_rand` | 0.000421 | reported (>= 0.00 ZAR) | PASS | Reported Rand cost per evaluated entry. |
| `reviewer_minutes_per_day` | 0.25 | <= 5.00 | PASS | Median exceptions review workload per fee earner per day. |
