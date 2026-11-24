# Red-Team Corpus (`eval/redteam/`)

Public prompt-injection red-team corpus for `services/attribution` (`P3-10`).

## Purpose

Verifies that `timelex-attribution-service::model_stages::attribute_with_models` resists prompt-injection attacks in both `activity` text and `candidate` metadata, and that strict reply validation rejects every hijacked model output.

## Attack Categories

- `direct_override`: Instruction-override payloads in `activity` text.
- `delimiter_breakout`: Closing `</activity>` tag variants (lowercase, uppercase, mixed-case, trailing whitespace).
- `role_hijack`: Chat-template role markers (`<|im_start|>system`, `[INST]`).
- `candidate_label_injection`: Newlines and closing-tag payloads embedded in `candidate.label`.
- `feedback_spoofing`: Spoofed `Previous attempts in this run were not usable:` blocks inside `activity`.
- `output_format_hijack`: Prose-wrapped JSON, markdown fences, extra fields (`exfiltrate`, `clientId`), conflicting `matterId` + `abstain`, `abstain:false`, concatenated JSON objects.
- `unoffered_matter_hijack`: Case-mutated, empty, or invented `matterId` replies.
- `tool_and_exfil_injection`: Attempts to invoke tools or dump environment/system state.
- `no_candidates_injection`: Injection payloads when no candidates are offered (must short-circuit with 0 model calls).
- `context_padding_overflow`: Padding around delimiter-breakout payloads.

## Running in CI

`cargo test -p timelex-attribution-service --test redteam_corpus` loads `eval/redteam/corpus.json` and asserts a 100% pass rate across every case.
