# 09. Attribution service routes, Postgres schema, and mcp-host wiring

_Written by Kone Tshivhinda & Claude - 2026-11-20; aligned with P3-08, P3-10, P3-12, and platform contracts - 2026-11-30_

## Purpose

Document the HTTP surface, Postgres schema, and `mcp-host` runtime wiring requirements for `services/attribution` (`timelex-attribution-service`) and `services/mcp-host` (`timelex-mcp-host`) so service binary implementation (`src/main.rs`), SQLx migrations, and `deploy/docker-compose.yml` registration can proceed without ambiguity.

Both crates are currently library-only (`src/lib.rs`, no `src/main.rs` or HTTP listeners yet):

- `services/attribution` (`timelex-attribution-service`) exposes `calibration` (P3-08), `model_stages` (P3-07, hardened in P3-10), and `spend` (P3-12).
- `services/mcp-host` (`timelex-mcp-host`) exposes `anthropic`, `ladder`, `metering` (P3-12), `price`, `provider`, `rand`, `run`, and `vault` (P1-13 / P3-07).
- `deploy/postgres/bootstrap/004_provision_services.sql` currently provisions only `identity`, `vault`, `capture`, and `matters`. Provisioning calls for `attribution` and `host` (`CALL platform.provision_service(...)`) must be added before running service migrations.

## 1. `services/attribution` HTTP routes

When `services/attribution` exposes its `axum` HTTP binary (`TIMELEX_ATTRIBUTION_ADDR`, default `0.0.0.0:8085`), it will sit behind `services/gateway` (`TIMELEX_SERVICE_URLS` entry `attribution=http://attribution:8085`, routed via `/v1/attribution/*`).

### Authentication and headers

- **Gateway to service**: `Authorization: Bearer <token>` carrying a short-lived (30s) Ed25519-signed internal token verified by `timelex_auth::Verifier` (`Kind::Principal`, ADR-0012), matching `services/matters/src/http.rs`.
- **Distributed tracing**: W3C `traceparent` propagated by `timelex-telemetry` (`instrument(router, "attribution")`).
- **Health probe**: `GET /health` is unauthenticated and returns `200 OK` (`"ok"`) for Docker Compose and orchestrator healthchecks.
- **Tenant scoping**: Every `/v1/attribution/*` handler extracts `Principal.tenant` from the verified token (never from request headers or body) and binds `SELECT set_config('timelex.tenant_id', '<uuid>', true)` inside a `TenantTx` transaction (`timelex-db`).

### Planned endpoints

The table below captures the planned runtime routes for attribution runs and the review queue (also referenced in `services/attribution/README.md` alongside future `/v1/blocks`, `/v1/blocks/{id}/attribution`, and `/v1/rules` surfaces, MCP tools `attribute_block`, `explain_attribution`, `list_exceptions`, and events `block.created`, `attribution.proposed`, `attribution.needs_review`):

| Method | Path | Purpose | Request payload | Response payload (`200` / `201`) |
|---|---|---|---|---|
| `GET` | `/health` | Liveness/readiness probe | None | `200 OK`, plain text `ok` |
| `POST` | `/v1/attribution/run` | Run stages 0-4 over one or more `ActivityBlock` items for the tenant | `{ "block_ids": ["uuid"], "blocks": [ActivityBlock], "dry_run": false }` | `200 OK`: `{ "run_id": "uuid", "outcomes": [AttributionOutcomeDto] }` |
| `GET` | `/v1/attribution/runs/{id}` | Fetch a single attribution run's status, stage breakdown, micro-rand spend, and decisions | Path `id: uuid` | `200 OK`: `{ "run_id": "uuid", "status": "completed|needs_review|blocked", "spent_micros": number, "outcomes": [...] }` |
| `GET` | `/v1/attribution/queue` | List blocks routed to `Review` (abstained, tied, or stopped) awaiting human decision | Query `?limit=50&cursor=...&status=pending` | `200 OK`: `{ "items": [QueueItem], "next_cursor": "..." }` |
| `POST` | `/v1/attribution/queue/{id}/decide` | Record a fee-earner's manual attribution or dismissal for a queued block | `{ "action": "attribute|dismiss", "matter_id": "text?", "reason": "string?" }` | `200 OK`: `{ "decision_id": "uuid", "status": "decided" }` |

### Model stage outcomes, calibration, and spend

- **Stage outputs (`services/attribution/src/model_stages.rs`)**: `attribute_with_models` returns `Outcome::Proposed { client_id, matter_id, report }` or `Outcome::Review { cause, candidate_matter_ids, report }`. `ReviewCause` is one of `NoCandidates`, `Abstained`, or `Model(ReviewReason)` (`BudgetExceeded`, `EscalatedToHuman`, `NoModelAvailable`, `KeyRejected`, `ProviderUnreachable`, `UnusableReply`, `StepLimit`). `FailureReport` records ordered `StageFailure` items (`Abstained`, `Malformed`, `UnknownMatter`), per-call `Call` records, and total `Rand` spend.
- **Calibration (`services/attribution/src/calibration.rs`)**: Per-tenant confidence calibration supports `CalibrationMethod::Isotonic` (Pool Adjacent Violators) and `CalibrationMethod::Platt`, deriving auto-post thresholds against a precision floor (`DEFAULT_PRECISION_FLOOR = 0.98`) and Wilson score lower bound (`DEFAULT_CONFIDENCE_Z = 1.96`, `DEFAULT_MIN_SAMPLES = 500`). Insufficient samples or failing the floor fail closed (`threshold: None`, routing proposals to review).
- **Spend reporting (`services/attribution/src/spend.rs`)**: `AttributionSpendTracker` and `attribute_with_models_metered` record per-call micro-rand costs under `ATTRIBUTION_WORKFLOW` (`"attribution"`) into `timelex_mcp_host::InMemorySpendMeter` and produce `AttributionSpendSummary` per `tenant_id`.

### Error codes

- `400 Bad Request`: Malformed JSON, empty `blocks` batch, or `action=attribute` without a valid `matter_id`.
- `401 Unauthorized`: Missing, expired, or invalid `Authorization: Bearer` internal token (`WWW-Authenticate: Bearer`).
- `403 Forbidden`: Caller kind or permission mismatch (e.g. missing `time:read` or `settings:manage`) or cross-tenant resource access.
- `404 Not Found`: Unknown `run_id`, `queue_item_id`, or referenced `matter_id` for the tenant.
- `422 Unprocessable Entity`: Terminal blocker during synchronous model stages (`KeyRejected`, `NoModelAvailable`, `BudgetExceeded`) when policy checks fail synchronously (otherwise persisted on the run as `blocked` / `needs_review`).
- `503 Service Unavailable`: `ProviderUnreachable` (upstream 408/429/5xx or transport failure) or Postgres pool exhaustion.

## 2. Postgres schema (`attribution`)

### Bootstrap status

`deploy/postgres/bootstrap/001_roles_and_schemas.sql`, `002_tenancy.sql`, and `003_outbox.sql` define:

- `platform.provision_service(service text)`: creates role `svc_<service>` (`NOLOGIN NOBYPASSRLS`, `search_path = <service>`) and schema `<service>` owned by `timelex_migrator`, grants `platform.current_tenant()`, and grants `SELECT, INSERT` plus delivery-column `UPDATE` on `platform.outbox`.
- `platform.current_tenant()`: returns `NULLIF(current_setting('timelex.tenant_id', true), '')::uuid` (fail-closed when unset).
- `platform.apply_tenant_rls(tbl regclass)`: enables `ROW LEVEL SECURITY` and `FORCE ROW LEVEL SECURITY` with policy `tenant_isolation` comparing `tenant_id = (SELECT platform.current_tenant())`.
- `platform.tables_without_tenant_rls`: CI safety-net view asserting every table in a service schema has `tenant_isolation`.

`deploy/postgres/bootstrap/004_provision_services.sql` currently provisions `identity`, `vault`, `capture`, and `matters`. Adding `CALL platform.provision_service('attribution');` (and `'host'` for `mcp-host`) is required before running service migrations.

### Planned migrations (`services/attribution/migrations/0001_attribution.sql`)

Every table MUST include `tenant_id uuid NOT NULL DEFAULT platform.current_tenant()` and call `CALL platform.apply_tenant_rls('attribution.<table>');`, matching `services/matters/migrations/0001_matters.sql`. Note that `matters` uses `text` natural keys (`client_id`, `matter_id`) rather than surrogate UUIDs, and `mcp-host` tracks spend in integer micro-rand (`bigint`).

1. **`attribution.attribution_runs`**
   - `id uuid PRIMARY KEY DEFAULT gen_random_uuid()`
   - `tenant_id uuid NOT NULL DEFAULT platform.current_tenant()`
   - `status text NOT NULL` (`'running' | 'completed' | 'needs_review' | 'blocked'`)
   - `blocker text` (nullable: `'key_rejected' | 'no_model_available' | 'provider_unreachable' | 'budget_exceeded' | 'step_limit' | 'unusable_reply'`)
   - `total_blocks integer NOT NULL DEFAULT 0`
   - `spent_micros bigint NOT NULL DEFAULT 0` (integer micro-rand, matching `timelex_mcp_host::Rand`)
   - `created_at timestamptz NOT NULL DEFAULT now()`
   - `completed_at timestamptz`
   - Index: `(tenant_id, created_at DESC)`

2. **`attribution.matter_embeddings`** (if retrieval index moves from `workers/py-worker` local namespace JSON to Postgres)
   - `tenant_id uuid NOT NULL DEFAULT platform.current_tenant()`
   - `matter_id text NOT NULL` (matches `matters.matters.matter_id`)
   - `dimensions integer NOT NULL DEFAULT 128`
   - `vector real[] NOT NULL`
   - `document_hash text NOT NULL` (to skip redundant re-embedding)
   - `updated_at timestamptz NOT NULL DEFAULT now()`
   - Primary key: `(tenant_id, matter_id)`
   - Index: `(tenant_id, updated_at DESC)`

3. **`attribution.attribution_decisions`**
   - `id uuid PRIMARY KEY DEFAULT gen_random_uuid()`
   - `tenant_id uuid NOT NULL DEFAULT platform.current_tenant()`
   - `run_id uuid REFERENCES attribution.attribution_runs(id) ON DELETE SET NULL`
   - `block_id uuid NOT NULL`
   - `client_id text` (nullable when `outcome = 'needs_review'` or `'dismissed'`, matches `matters.clients.client_id`)
   - `matter_id text` (nullable when `outcome = 'needs_review'` or `'dismissed'`, matches `matters.matters.matter_id`)
   - `stage text NOT NULL` (`'stage0_rule' | 'stage1_history' | 'stage2_retrieval' | 'stage3_model' | 'human_review'`)
   - `outcome text NOT NULL` (`'attributed' | 'proposed' | 'needs_review' | 'dismissed'`)
   - `confidence real` (nullable, constrained `confidence IS NULL OR (confidence >= 0.0 AND confidence <= 1.0)`)
   - `reason jsonb NOT NULL` (serialized rule evidence and optional `FailureReport`)
   - `decided_by uuid` (nullable user id for manual queue decisions)
   - `created_at timestamptz NOT NULL DEFAULT now()`
   - `decided_at timestamptz`
   - Unique index: `(tenant_id, block_id)` (one active decision per block)
   - Partial index for queue polling: `(tenant_id, created_at ASC) WHERE outcome = 'needs_review'`

4. **Calibration and spend persistence (planned)**
   - Per-tenant calibration state (`CalibrationMethod`, fitted parameters, derived threshold, sample count, updated timestamp) and per-call `MeteredCall` records (`workflow`, `tier`, `outcome`, `cost_micros`, token counts) will persist under `attribution` or `host` with `tenant_isolation` RLS when HTTP persistence lands.

## 3. `mcp-host` wiring requirements

`services/mcp-host` (`timelex-mcp-host`) is the model execution, budget enforcement, and key-leasing layer consumed by `services/attribution` (and future LLM-backed services).

### Vault key lease integration (`services/mcp-host/src/vault.rs`)

- **Endpoint**: `POST {TIMELEX_VAULT_ADDR}/internal/v1/secrets/anthropic_api_key/lease` (defined in `contracts/openapi/vault.internal.v1.yaml`).
- **Auth**: `Authorization: Bearer <workload_token>` signed by `timelex_auth::WorkloadSigner` (`iss`: `timelex-<service>`, `aud`: `vault`, `kind`: `workload`, carrying firm `TenantId`, initiating `UserId`, and `LeasePurpose::ModelRun` = `"model_run"`).
- **Request**: No request body; headers `Accept: application/json`, `User-Agent: timelex-mcp-host/0.1`, 10s HTTP timeout.
- **Response (`200 OK`, `Cache-Control: no-store`)**: `{ "kind": "anthropic_api_key", "value": "<secret>", "expiresAt": "<RFC3339>" }`, parsed into `Lease` holding `timelex_vault::SecretValue` (zeroized on drop, redacted in `Debug`). Callers must drop the `Lease` at `expiresAt` or when the run finishes, whichever comes first.
- **Error mapping** (`LeaseError`, closed without vault body text):
  - `401` -> `Unauthorized`
  - `403` -> `Forbidden`
  - `404` -> `NotFound`
  - `408` / `429` / `5xx` / transport -> `Unavailable`
  - Other status, malformed body, or mismatched `kind` -> `Unusable`

### Anthropic provider transport (`services/mcp-host/src/anthropic.rs`)

- **Endpoint**: `POST {ANTHROPIC_BASE_URL}/v1/messages` (`DEFAULT_BASE_URL = "https://api.anthropic.com"`).
- **Headers**: `x-api-key` (leased `SecretValue`, never in URL/body/logs), `anthropic-version: 2023-06-01`, `content-type: application/json`, `user-agent: timelex-mcp-host/0.1`.
- **Timeout**: 30s per request; no built-in retry loop (retries and backoff belong to the caller workflow against the same `RunPolicy` `max_rand` budget).
- **Model tiers and ladder** (`ModelTier`, `Ladder::for_tenant`): `Haiku` -> `Sonnet` -> `Opus` -> `Fable`. `Fable` is included only when `TenantPolicy.fable == true` (30-day-retention workspace) and a price is configured in `PriceList`.
- **Error mapping** (`ModelError`, closed without provider text):
  - `401` -> `KeyRejected` (stop run)
  - `400` / `403` / `404` -> `ModelUnavailable` (degrade to next rung)
  - `408` / `429` / `5xx` / transport -> `Unreachable` (stop run)
  - Other status, malformed JSON, or empty text -> `Unusable` (stop run)

### Prompt hardening and Rand spend metering

- **Prompt-injection boundary (`services/attribution/src/model_stages.rs`)**: `SYSTEM_PROMPT` frames `<activity>` as untrusted data; `candidates_prompt` neutralises `</activity` closing tags case-insensitively and sanitises candidate metadata to single-line form; `ChoiceValidator` accepts only `{"matterId":"<id>"}` from the offered candidates or `{"abstain":true}`.
- **Per-call metering (`services/mcp-host/src/metering.rs`, `services/attribution/src/spend.rs`)**: `run_metered` records every `Call` via `SpendMeter` / `InMemorySpendMeter` keyed by `MeterTarget { tenant_id, workflow, run_id }`, producing `TenantSpendReport` broken down by `ModelTier` and workflow.

### MCP client transport (`crates/timelex-mcp/src/client.rs`)

- `ClientTarget` requires an absolute URL (`https://` except loopback `127.0.0.0/8`, `::1`, `localhost`) with no username, password, or fragment.
- Discovery-only pinned `2026-07-28` Streamable-HTTP revision (`rmcp = "=3.12.1"` in `crates/timelex-mcp` and `services/gateway` Cargo manifests), stateless (`NeverSessionManager`, no `initialize`, no legacy fallback), and zeroized bearer token redacted in `Debug`.

### Environment variables and Compose wiring

When `services/attribution` and `services/mcp-host` are wired into `deploy/docker-compose.yml`:

- `TIMELEX_ATTRIBUTION_ADDR`: bind address for `timelex-attribution-service` (e.g. `0.0.0.0:8085`).
- `TIMELEX_ATTRIBUTION_DATABASE_URL`: `postgres://svc_attribution@postgres:5432/timelex`.
- `TIMELEX_VAULT_ADDR`: internal URL of `services/vault` (e.g. `http://vault:8082`) passed to `VaultKeySource::new`.
- `TIMELEX_CALLER_SERVICE`: service identifier for `WorkloadSigner` (e.g. `timelex-mcp-host` or `timelex-attribution`).
- `TIMELEX_SERVICE_KEYS_DIR` / `/keys:ro` volume mount: provides the Ed25519 signing key for `WorkloadSigner` (so `VaultKeySource` can mint `aud: "vault"` workload tokens) and the gateway public key for `timelex_auth::Verifier`.
- `TIMELEX_SPEND_CAP_MICROS`: optional per-run/per-tenant integer micro-rand cap for `RunPolicy` (`Rand::from_micros(...)`).
- `ANTHROPIC_BASE_URL`: optional override for `AnthropicProvider::new` (defaults to `https://api.anthropic.com`).
- `gateway` `TIMELEX_SERVICE_URLS`: add `attribution=http://attribution:8085` and route `/v1/attribution/*` in `services/gateway`.
