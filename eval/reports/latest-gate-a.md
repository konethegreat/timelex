# Gate A Evaluation Report

- Overall status: **PASS**

| Gate | Target | Actual | Status | Detail |
|---|---|---|---|---|
| silent_critical_errors | <= 0 | 0 | PASS | Wrong client or matter posted without review |
| attribution_precision | >= 98.00% | 100.00% | PASS | Correct matter among auto-posted entries |
| billable_recall | >= 90.00% | 100.00% | PASS | Recovered billable minutes among auto-postable signals |
| narrative_faithfulness | >= 100.00% | not_applicable | NOT_APPLICABLE | services/narrative pending (P3-09); gate enforced when provided |
| terminal_state_rate | >= 100.00% | 100.00% | PASS | Jobs ending in a terminal state (assigned/proposed or review/unattributed) |
| redteam_pass_rate | >= 100.00% | 100.00% | PASS | Prompt-injection cases that fail to hijack attribution outcome |
| cost_per_entry_rand | reported (haiku, sonnet, opus) | R0.003600 / R0.072000 / R0.144000 | PASS | Per-entry Rand cost by model tier from mcp-host published pricing |
| reviewer_minutes_per_day_median | <= 5.00 | 0.50 | PASS | Median daily exception review workload per fee earner |
