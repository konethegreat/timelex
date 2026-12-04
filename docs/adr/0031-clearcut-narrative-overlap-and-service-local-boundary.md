# ADR-0031: ClearCut narrative overlap and service-local boundary

- **Status:** Accepted
- **Date:** 2026-12-04
- **Task:** P3-09 (ClearCut narrative overlap research and shared-library vs service-local decision)
- **Relates to:** [ADR-0001](0001-service-boundaries-and-contract-first.md), [ADR-0008](0008-clearcut-relationship.md), [ADR-0017](0017-new-service-generator.md), [research 04 section 5](../research/04-autonomous-capture-design.md)

## Context

[ADR-0008](0008-clearcut-relationship.md) established that TimeLex and [ClearCut](https://github.com/konethegreat/clearcut) are separate repositories with no Rust crate dependency in Phases 1 to 5, while flagging the cited-narration and number-guard pattern as a candidate for extraction into a shared `evidence-narration` library if both implementations match when Phase 3 builds `services/narrative`.

Before scaffolding `services/narrative`, we inspected ClearCut's actual implementation in `clearcut-core::narration` (`narration/mod.rs`, `narration/format.rs`, `narration/report/mod.rs`, `narration/guard/mod.rs`, and `narration/guard/scan.rs`) and compared it against TimeLex's Phase 3 requirements in [services/narrative/README.md](../../services/narrative/README.md), [research 04](../research/04-autonomous-capture-design.md), [contracts/mcp/tools.md](../../contracts/mcp/tools.md), and `eval/harness`.

### Overlap findings

1. **ClearCut's `narration` module is tightly coupled to invoice domain types.**
   - `narration/mod.rs` defines `Sentence { text, cites: Vec<EventId> }`, `Narrative`, and `template(&EventPayload)` over ClearCut invoice events (`InvoiceNumberStated`, `SupplierIdentified`, `LineItemBilled`, `VatCalculated`, `TotalsStated`, `DueDateStated`, `CreditNoteReferenced`).
   - `narration/format.rs` formats `Money`, `Currency`, `TaxCategory`, `quantity_milli`, `rate_bps`, and full-month `Date` values, using no-break spaces (`U+00A0`) for thousands grouping (`R15\u{00a0}000.00`).
   - `narration/report/mod.rs` groups sentences by ClearCut's `EventGroup`, `EventType`, and `Severity` taxonomy.

2. **TimeLex's `services/narrative` serves a different domain and policy surface.**
   - Inputs are `TimeBlock`, `ActivityEvent`, and `attribution.proposed` records rather than invoice extraction events.
   - Facts to narrate are date, duration (decimal hours, minutes, and billing units from `timelex-units`), participants, document titles, event kind, and matter context.
   - TimeLex requires per-client style configuration, prohibited-wording rules (outside-counsel guidelines), privilege/redaction checks before narratives leave the platform, optional LLM smoothing via `mcp-host`, multi-tenant Postgres RLS (`narrative` schema), REST (`/v1/narratives`), MCP (`narrate_entry`, `check_narrative`), and outbox events (`narrative.created`).

3. **Only ~200 lines of scanner logic overlap conceptually.**
   - ClearCut's `guard/scan.rs` (~205 lines of zero-regex Rust depending only on `time::{Date, Month}`) scans ASCII digit runs, NBSP-grouped thousands, signs across up to three uppercase currency letters, and `30 April 2026` / `2026-04-30` dates.
   - TimeLex's number guard shares the same invariant (every numeral and date in a narrative must exist in its cited evidence, falling back to deterministic templates on any violation) but must parse time-entry token shapes such as decimal durations (`0.3 h`, `1.5 hrs`), minutes (`18 min`), colon durations (`0:18`), and billing units rather than NBSP-grouped ZAR invoice totals.

## Decision

1. **Implement `services/narrative` service-locally in TimeLex for Phase 3.** Do not extract a shared `evidence-narration` repository or crate now, and do not add a crate dependency on `clearcut-core` (preserving ADR-0008).
2. **Keep the pure narration and number-guard core decoupled inside `services/narrative`.** Separate deterministic templates, per-client style/prohibited-wording checks, and the number guard from HTTP/Axum, Postgres/RLS, and `mcp-host` LLM smoothing so the core has zero I/O dependencies and is easy to test and extract later if needed.
3. **Adopt ClearCut's proven guard invariants with TimeLex token rules.** Every sentence cites at least one source event or block ID; templates render facts deterministically without inventing computed figures; and the guard rejects the full candidate and falls back to the deterministic template on any unverified numeral, unverified date, or missing/invalid citation.
4. **Defer any shared-library extraction until post-Phase 5.** Revisit extraction into `evidence-narration` only after both ClearCut's LLM smoothing and TimeLex's `services/narrative` plus `time-ledger` are running in production and their citation and guard interfaces stabilise.

## Alternatives considered

- **Extract a shared `evidence-narration` crate immediately.** Rejected: only ~200 lines of digit/date scanning logic overlap, token shapes diverge (currency/VAT vs durations/units), and cross-repo versioning would slow Phase 3 delivery without removing meaningful duplication.
- **Depend on `clearcut-core` as a git or path crate.** Rejected: violates ADR-0008, pulls invoice domain types (`EventPayload`, `Money`, `TaxCategory`) into TimeLex, and couples release cadences.
- **Create a new workspace library crate `crates/timelex-narrative` upfront.** Rejected for now: `services/narrative` is the sole consumer in Phase 3. Keeping a pure internal module (and exposing a library target alongside the service binary if tests or `eval/harness` need it) avoids premature crate proliferation while keeping extraction trivial.

## Consequences

- **Unblocked Phase 3 scaffolding:** `services/narrative` can be scaffolded directly with `tools/new-service` (ADR-0017) with no external repository coordination.
- **Clear Gate A path:** Implementing the deterministic templates, style config, and number guard inside `services/narrative` directly enables Gate A's `narrative_faithfulness` check in `eval/harness`.
- **Accepted minor duplication:** Re-implementing ~200 lines of pure Rust digit/date scanning tailored to time entries is cheaper and safer than premature cross-repo coupling.
