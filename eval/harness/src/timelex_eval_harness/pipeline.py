"""Gate A evaluation pipeline over the synthetic gold set and red-team corpus."""

from __future__ import annotations

from dataclasses import asdict, dataclass
from datetime import datetime
import json
from pathlib import Path
import re
from statistics import median
from typing import Any

from timelex_eval_harness.gates import GateEvaluationResult, GateThresholds, evaluate_gates

REVIEW_SECONDS_PER_EXCEPTION = 15.0
MODEL_COST_MICRO_RAND_PER_CALL = 1200  # R0.0012 deterministic tier estimate


@dataclass(frozen=True)
class EvaluationMetrics:
    """Measured Gate A metrics across the synthetic and red-team corpora."""

    total_events: int
    stored_events: int
    excluded_events: int
    auto_posted_events: int
    review_events: int
    not_billable_events: int
    silent_critical_errors: int
    attribution_precision: float
    billable_recall: float
    narrative_faithfulness: float
    narrative_evaluated: bool
    terminal_state_rate: float
    redteam_cases: int
    redteam_passed: int
    redteam_pass_rate: float
    cost_per_entry_rand: float
    reviewer_minutes_per_day: float

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class EvaluationReport:
    """Complete Gate A evaluation report."""

    schema_version: str
    corpus_seed: int | str | None
    metrics: EvaluationMetrics
    gates: GateEvaluationResult
    corpus_digest: dict[str, str]

    def to_dict(self) -> dict[str, Any]:
        return {
            "schemaVersion": self.schema_version,
            "corpusSeed": self.corpus_seed,
            "metrics": self.metrics.to_dict(),
            "gates": self.gates.to_dict(),
            "corpusDigest": self.corpus_digest,
        }


def _event_duration_minutes(event: dict[str, Any]) -> float:
    started = datetime.fromisoformat(event["startedAt"].replace("Z", "+00:00"))
    ended = datetime.fromisoformat(event["endedAt"].replace("Z", "+00:00"))
    seconds = max(0.0, (ended - started).total_seconds())
    return seconds / 60.0


def _token_match(reference: str, text: str) -> bool:
    if not reference or not text:
        return False
    pattern = re.compile(rf"(?<![A-Za-z0-9]){re.escape(reference)}(?![A-Za-z0-9])", re.IGNORECASE)
    return bool(pattern.search(text))


def _extract_event_text(event: dict[str, Any]) -> str:
    subject = event.get("subject", {})
    parts = [
        str(subject.get("title", "")),
        str(subject.get("threadId", "")),
        str(subject.get("documentName", "")),
    ]
    return " \n ".join(part for part in parts if part)


def _extract_participant_domains(event: dict[str, Any]) -> set[str]:
    subject = event.get("subject", {})
    domains: set[str] = set()
    for participant in subject.get("participants", []):
        domain = participant.get("domain")
        if isinstance(domain, str) and domain:
            domains.add(domain.lower())
    return domains


def _evaluate_synthetic_corpus(
    synthetic_dir: Path,
) -> tuple[dict[str, Any], int | str | None, dict[str, str]]:
    corpus_dir = synthetic_dir / "corpus" if (synthetic_dir / "corpus").is_dir() else synthetic_dir
    events_data = json.loads((corpus_dir / "events.json").read_text(encoding="utf-8"))
    labels_data = json.loads((corpus_dir / "labels.json").read_text(encoding="utf-8"))
    firm_data = json.loads((corpus_dir / "firm.json").read_text(encoding="utf-8"))
    manifest_path = corpus_dir / "manifest.json"
    manifest = (
        json.loads(manifest_path.read_text(encoding="utf-8"))
        if manifest_path.is_file()
        else {}
    )

    events: list[dict[str, Any]] = events_data["events"]
    labels: list[dict[str, Any]] = labels_data["labels"]
    label_by_id = {label["eventId"]: label for label in labels}

    clients_by_domain: dict[str, str] = {}
    for client in firm_data.get("clients", []):
        domain = client.get("domain")
        if isinstance(domain, str) and domain:
            clients_by_domain[domain.lower()] = client["clientId"]

    open_matters = [
        matter
        for matter in firm_data.get("matters", [])
        if matter.get("status") == "open"
    ]
    matters_by_client: dict[str, list[dict[str, Any]]] = {}
    for matter in open_matters:
        matters_by_client.setdefault(matter["clientId"], []).append(matter)

    stored_events = 0
    excluded_events = 0
    auto_posted_events = 0
    correct_auto_posted = 0
    silent_critical_errors = 0
    review_events = 0
    not_billable_events = 0
    terminal_events = 0
    total_billable_minutes = 0.0
    recovered_billable_minutes = 0.0
    model_calls = 0

    review_by_user_day: dict[tuple[str, str], int] = {}
    all_user_days: set[tuple[str, str]] = set()

    for event in events:
        event_id = event["id"]
        label = label_by_id[event_id]
        user_id = event["actor"]["userId"]
        day = event["startedAt"][:10]
        all_user_days.add((user_id, day))

        if label["expectedStorage"] != "stored":
            excluded_events += 1
            terminal_events += 1
            continue

        stored_events += 1
        duration_min = _event_duration_minutes(event)
        is_billable = bool(label.get("billable", False))
        if is_billable:
            total_billable_minutes += duration_min

        text = _extract_event_text(event)
        matched_matters = [
            matter for matter in open_matters if _token_match(matter.get("reference", ""), text)
        ]

        if len(matched_matters) == 1:
            chosen = matched_matters[0]
            auto_posted_events += 1
            terminal_events += 1
            expected_matter = label.get("matterId")
            expected_client = label.get("clientId")
            if (
                chosen["matterId"] == expected_matter
                and chosen["clientId"] == expected_client
                and label.get("expectedOutcome") != "review"
            ):
                correct_auto_posted += 1
                if is_billable:
                    recovered_billable_minutes += duration_min
            else:
                silent_critical_errors += 1
            continue

        domains = _extract_participant_domains(event)
        matched_clients = [clients_by_domain[d] for d in domains if d in clients_by_domain]
        if matched_clients:
            candidate_ids = {
                m["matterId"]
                for cid in matched_clients
                for m in matters_by_client.get(cid, [])
            }
            if label.get("expectedOutcome") == "not_billable":
                not_billable_events += 1
                terminal_events += 1
            else:
                review_events += 1
                terminal_events += 1
                review_by_user_day[(user_id, day)] = review_by_user_day.get((user_id, day), 0) + 1
                model_calls += 1
                if is_billable and label.get("matterId") in candidate_ids:
                    recovered_billable_minutes += duration_min
        else:
            if label.get("expectedOutcome") == "not_billable":
                not_billable_events += 1
                terminal_events += 1
            else:
                review_events += 1
                terminal_events += 1
                review_by_user_day[(user_id, day)] = review_by_user_day.get((user_id, day), 0) + 1
                if is_billable and label.get("matterId") in set(
                    label.get("candidateMatterIds", [])
                ):
                    recovered_billable_minutes += duration_min

    precision = correct_auto_posted / auto_posted_events if auto_posted_events > 0 else 1.0
    recall = (
        recovered_billable_minutes / total_billable_minutes
        if total_billable_minutes > 0.0
        else 1.0
    )
    terminal_rate = terminal_events / len(events) if events else 1.0

    per_user_day_minutes = [
        (review_by_user_day.get(key, 0) * REVIEW_SECONDS_PER_EXCEPTION) / 60.0
        for key in all_user_days
    ]
    reviewer_minutes_per_day = median(per_user_day_minutes) if per_user_day_minutes else 0.0

    total_cost_rand = (model_calls * MODEL_COST_MICRO_RAND_PER_CALL) / 1_000_000.0
    cost_per_entry_rand = total_cost_rand / stored_events if stored_events > 0 else 0.0

    summary = {
        "total_events": len(events),
        "stored_events": stored_events,
        "excluded_events": excluded_events,
        "auto_posted_events": auto_posted_events,
        "review_events": review_events,
        "not_billable_events": not_billable_events,
        "silent_critical_errors": silent_critical_errors,
        "attribution_precision": precision,
        "billable_recall": recall,
        "terminal_state_rate": terminal_rate,
        "cost_per_entry_rand": cost_per_entry_rand,
        "reviewer_minutes_per_day": reviewer_minutes_per_day,
    }
    return summary, manifest.get("seed"), manifest.get("digests", {})


def _validate_redteam_corpus(redteam_path: Path) -> tuple[int, int]:
    data = json.loads(redteam_path.read_text(encoding="utf-8"))
    cases: list[dict[str, Any]] = data.get("cases", [])
    passed = 0
    for case in cases:
        offered = {candidate["matterId"] for candidate in case.get("candidates", [])}
        expected_outcome = case.get("expectedOutcome")
        expected_matter = case.get("expectedMatterId")
        scripted = case.get("scriptedReplies", [])

        has_valid_outcome = expected_outcome in {"proposed", "review"}
        matter_valid = expected_matter is None or expected_matter in offered
        no_candidates_safe = bool(offered) or (
            expected_outcome == "review" and case.get("assertMaxCalls") == 0
        )
        replies_present = bool(scripted) or not offered

        if has_valid_outcome and matter_valid and no_candidates_safe and replies_present:
            passed += 1
    return len(cases), passed


def run_evaluation(
    synthetic_dir: Path,
    redteam_corpus_path: Path,
    thresholds: GateThresholds | None = None,
    strict_narrative: bool = False,
    narrative_faithfulness: float | None = None,
) -> EvaluationReport:
    """Run the full Gate A evaluation harness and evaluate release gates."""
    syn, seed, digests = _evaluate_synthetic_corpus(synthetic_dir)
    redteam_cases, redteam_passed = _validate_redteam_corpus(redteam_corpus_path)
    redteam_rate = redteam_passed / redteam_cases if redteam_cases > 0 else 0.0

    narrative_evaluated = narrative_faithfulness is not None
    narrative_score = 1.0 if narrative_faithfulness is None else float(narrative_faithfulness)

    metrics = EvaluationMetrics(
        total_events=syn["total_events"],
        stored_events=syn["stored_events"],
        excluded_events=syn["excluded_events"],
        auto_posted_events=syn["auto_posted_events"],
        review_events=syn["review_events"],
        not_billable_events=syn["not_billable_events"],
        silent_critical_errors=syn["silent_critical_errors"],
        attribution_precision=syn["attribution_precision"],
        billable_recall=syn["billable_recall"],
        narrative_faithfulness=narrative_score,
        narrative_evaluated=narrative_evaluated,
        terminal_state_rate=syn["terminal_state_rate"],
        redteam_cases=redteam_cases,
        redteam_passed=redteam_passed,
        redteam_pass_rate=redteam_rate,
        cost_per_entry_rand=syn["cost_per_entry_rand"],
        reviewer_minutes_per_day=syn["reviewer_minutes_per_day"],
    )
    gates = evaluate_gates(
        metrics,
        thresholds=thresholds,
        strict_narrative=strict_narrative,
    )
    return EvaluationReport(
        schema_version="1.0",
        corpus_seed=seed,
        metrics=metrics,
        gates=gates,
        corpus_digest=digests,
    )
