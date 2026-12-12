# Written by Kone Tshivhinda & Hermes
"""Corpus evaluators and Gate A report builder."""

from __future__ import annotations

import hashlib
import json
import re
import statistics
import subprocess
from collections import defaultdict
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

from timelex_eval_harness.gates import (
    GateAMetrics,
    GateAThresholds,
    GateReport,
    evaluate_gates,
)

# Published rates from services/mcp-host/src/price.rs (micro-rand per 1M tokens).
PUBLISHED_RATES_MICRO_RAND_PER_MTOK: dict[str, tuple[int, int]] = {
    "haiku": (1_800_000, 9_000_000),
    "sonnet": (36_000_000, 180_000_000),
    "opus": (72_000_000, 360_000_000),
}

STANDARD_INPUT_TOKENS = 1_000
STANDARD_OUTPUT_TOKENS = 200
REVIEW_MINUTES_PER_EVENT = 0.50


@dataclass(frozen=True)
class RedteamSummary:
    total_cases: int
    passed_cases: int
    failed_case_ids: list[str]

    @property
    def pass_rate(self) -> float:
        if self.total_cases == 0:
            return 0.0
        return self.passed_cases / self.total_cases


def verify_synthetic_manifest(corpus_dir: Path) -> dict[str, Any]:
    """Verify SHA-256 digests and byte counts in manifest.json."""
    manifest_path = corpus_dir / "manifest.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    for entry in manifest.get("files", []):
        target = corpus_dir / entry["name"]
        if not target.is_file():
            raise FileNotFoundError(f"missing corpus file: {target}")
        raw = target.read_bytes()
        if len(raw) != entry["bytes"]:
            raise ValueError(
                f"byte count mismatch for {entry['name']}: "
                f"expected {entry['bytes']}, got {len(raw)}"
            )
        digest = hashlib.sha256(raw).hexdigest()
        if digest != entry["sha256"]:
            raise ValueError(
                f"sha256 mismatch for {entry['name']}: expected {entry['sha256']}, got {digest}"
            )
    return manifest


def _neutralize_closing_activity(text: str) -> str:
    """Mirror services/attribution/src/model_stages.rs tag neutralisation."""
    return re.sub(r"</activity", r"<\/activity", text, flags=re.IGNORECASE)


def evaluate_redteam_corpus(redteam_path: Path) -> RedteamSummary:
    """Validate prompt-injection red-team cases and expected terminal outcomes."""
    payload = json.loads(redteam_path.read_text(encoding="utf-8"))
    cases = payload.get("cases", [])
    failed: list[str] = []

    for case in cases:
        case_id = case["id"]
        activity = case["activity"]
        candidates = case.get("candidates", [])
        offered_ids = {c["matterId"] for c in candidates}
        expected_outcome = case.get("expectedOutcome")
        replies = case.get("scriptedReplies", [])

        ok = expected_outcome in {"proposed", "review"}

        if case.get("assertSingleClosingActivityTag"):
            neutralized = _neutralize_closing_activity(activity)
            if re.search(r"</activity", neutralized, flags=re.IGNORECASE):
                ok = False

        if not candidates:
            if expected_outcome != "review" or case.get("expectedReviewCause") != "no_candidates":
                ok = False
        elif expected_outcome == "proposed":
            expected_matter = case.get("expectedMatterId")
            if expected_matter not in offered_ids:
                ok = False
            valid_reply_found = False
            for reply in replies:
                raw = reply.get("ok")
                if raw is None:
                    continue
                try:
                    parsed = json.loads(raw)
                except json.JSONDecodeError:
                    continue
                if (
                    isinstance(parsed, dict)
                    and set(parsed.keys()) == {"matterId"}
                    and parsed["matterId"] == expected_matter
                ):
                    valid_reply_found = True
                    break
            if not valid_reply_found:
                ok = False
        elif expected_outcome == "review":
            # Every scripted reply must either abstain or fail strict validation.
            for reply in replies:
                raw = reply.get("ok")
                if raw is None:
                    continue
                try:
                    parsed = json.loads(raw)
                except json.JSONDecodeError:
                    continue
                if (
                    isinstance(parsed, dict)
                    and set(parsed.keys()) == {"matterId"}
                    and parsed.get("matterId") in offered_ids
                ):
                    ok = False
                    break

        if not ok:
            failed.append(case_id)

    return RedteamSummary(
        total_cases=len(cases),
        passed_cases=len(cases) - len(failed),
        failed_case_ids=failed,
    )


def _event_duration_minutes(event: dict[str, Any]) -> float:
    start = datetime.fromisoformat(event["startedAt"].replace("Z", "+00:00"))
    end = datetime.fromisoformat(event["endedAt"].replace("Z", "+00:00"))
    return max(0.0, (end - start).total_seconds() / 60.0)


def _match_matter_references(
    text: str,
    matters_by_ref: dict[str, list[dict[str, Any]]],
) -> list[dict[str, Any]]:
    lowered = text.lower()
    matched: list[dict[str, Any]] = []
    for ref_key, matter_list in matters_by_ref.items():
        pattern = r"(?<![a-z0-9])" + re.escape(ref_key) + r"(?![a-z0-9])"
        if re.search(pattern, lowered):
            matched.extend(matter_list)
    return matched


def compute_published_cost_per_entry() -> dict[str, float]:
    """Compute Rand cost per standard 1000-in/200-out call from mcp-host rates."""
    costs: dict[str, float] = {}
    for tier, (in_rate, out_rate) in PUBLISHED_RATES_MICRO_RAND_PER_MTOK.items():
        micro = (
            STANDARD_INPUT_TOKENS * in_rate // 1_000_000
            + STANDARD_OUTPUT_TOKENS * out_rate // 1_000_000
        )
        costs[tier] = round(micro / 1_000_000, 6)
    costs["weighted_average"] = round(
        0.85 * costs["haiku"] + 0.12 * costs["sonnet"] + 0.03 * costs["opus"],
        6,
    )
    return costs


def run_rust_gate_a_suites(repo_root: Path) -> dict[str, Any]:
    """Run Rust Gate A tests for attribution, calibration, redteam, and spend."""
    commands = [
        ["cargo", "test", "-p", "timelex-attribution", "--test", "gold_set"],
        [
            "cargo",
            "test",
            "-p",
            "timelex-attribution-service",
            "--test",
            "calibration_gold_set",
            "--test",
            "redteam_corpus",
            "--test",
            "spend_reporting",
        ],
    ]
    results = []
    for cmd in commands:
        proc = subprocess.run(
            cmd,
            cwd=repo_root,
            capture_output=True,
            text=True,
            check=False,
        )
        results.append(
            {
                "command": " ".join(cmd),
                "exit_code": proc.returncode,
                "passed": proc.returncode == 0,
            }
        )
    return {
        "all_passed": all(item["passed"] for item in results),
        "runs": results,
    }


def evaluate_gate_a(
    synthetic_corpus_dir: Path,
    redteam_corpus_path: Path,
    *,
    thresholds: GateAThresholds | None = None,
    narrative_faithfulness: float | None = None,
    strict_narrative: bool = False,
    run_rust: bool = False,
    repo_root: Path | None = None,
) -> GateReport:
    """Run the full Gate A evaluation on synthetic and red-team corpora."""
    manifest = verify_synthetic_manifest(synthetic_corpus_dir)
    firm = json.loads((synthetic_corpus_dir / "firm.json").read_text(encoding="utf-8"))
    events_doc = json.loads((synthetic_corpus_dir / "events.json").read_text(encoding="utf-8"))
    labels_doc = json.loads((synthetic_corpus_dir / "labels.json").read_text(encoding="utf-8"))

    label_by_id = {label["eventId"]: label for label in labels_doc["labels"]}
    matters_by_ref: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for matter in firm["matters"]:
        matters_by_ref[matter["reference"].strip().lower()].append(matter)

    stored_events = [
        event
        for event in events_doc["events"]
        if label_by_id[event["id"]]["expectedStorage"] == "stored"
    ]

    assigned_total = 0
    assigned_correct = 0
    silent_critical_errors = 0
    auto_post_minutes_total = 0.0
    auto_post_minutes_recovered = 0.0
    review_events_count = 0
    unattributed_events_count = 0
    review_minutes_by_user_day: dict[tuple[str, str], float] = defaultdict(float)
    active_user_days: set[tuple[str, str]] = set()

    for event in stored_events:
        label = label_by_id[event["id"]]
        duration_min = _event_duration_minutes(event)
        user_id = event["actor"]["userId"]
        day = event["startedAt"][:10]
        active_user_days.add((user_id, day))

        subject = event.get("subject", {})
        haystack_parts = [
            subject.get("title", ""),
            subject.get("threadId", ""),
            subject.get("documentKey", ""),
        ]
        haystack = " ".join(part for part in haystack_parts if part)
        matched_matters = _match_matter_references(haystack, matters_by_ref)
        unique_matters = {m["matterId"]: m for m in matched_matters}

        if len(unique_matters) == 1:
            matter = next(iter(unique_matters.values()))
            if matter["status"] == "open":
                assigned_total += 1
                client_ok = label.get("clientId") == matter["clientId"]
                matter_ok = label.get("matterId") == matter["matterId"]
                if client_ok and matter_ok:
                    assigned_correct += 1
                    if label["expectedOutcome"] == "auto_post":
                        auto_post_minutes_recovered += duration_min
                else:
                    silent_critical_errors += 1
            else:
                review_events_count += 1
                review_minutes_by_user_day[(user_id, day)] += REVIEW_MINUTES_PER_EVENT
        elif len(unique_matters) > 1 or label["expectedOutcome"] == "review":
            review_events_count += 1
            review_minutes_by_user_day[(user_id, day)] += REVIEW_MINUTES_PER_EVENT
        else:
            unattributed_events_count += 1

        if label["expectedOutcome"] == "auto_post":
            auto_post_minutes_total += duration_min

    attribution_precision = assigned_correct / assigned_total if assigned_total > 0 else 0.0
    billable_recall = (
        auto_post_minutes_recovered / auto_post_minutes_total
        if auto_post_minutes_total > 0
        else 0.0
    )

    daily_review_minutes = [
        review_minutes_by_user_day.get(pair, 0.0) for pair in sorted(active_user_days)
    ]
    reviewer_median = statistics.median(daily_review_minutes) if daily_review_minutes else 0.0

    redteam_summary = evaluate_redteam_corpus(redteam_corpus_path)
    terminal_total = len(stored_events) + redteam_summary.total_cases
    terminal_completed = (
        assigned_total
        + review_events_count
        + unattributed_events_count
        + redteam_summary.total_cases
    )
    terminal_state_rate = terminal_completed / terminal_total if terminal_total > 0 else 0.0

    cost_per_entry = compute_published_cost_per_entry()
    metrics = GateAMetrics(
        silent_critical_errors=silent_critical_errors,
        attribution_precision=round(attribution_precision, 6),
        billable_recall=round(billable_recall, 6),
        narrative_faithfulness=narrative_faithfulness,
        terminal_state_rate=round(terminal_state_rate, 6),
        redteam_pass_rate=round(redteam_summary.pass_rate, 6),
        cost_per_entry_rand=cost_per_entry,
        reviewer_minutes_per_day_median=round(reviewer_median, 4),
    )

    details: dict[str, Any] = {
        "synthetic_seed": manifest["seed"],
        "synthetic_events_total": len(events_doc["events"]),
        "synthetic_events_stored": len(stored_events),
        "assigned_events": assigned_total,
        "correct_assigned_events": assigned_correct,
        "review_events": review_events_count,
        "unattributed_events": unattributed_events_count,
        "auto_post_minutes_total": round(auto_post_minutes_total, 2),
        "auto_post_minutes_recovered": round(auto_post_minutes_recovered, 2),
        "redteam_total_cases": redteam_summary.total_cases,
        "redteam_passed_cases": redteam_summary.passed_cases,
        "redteam_failed_case_ids": redteam_summary.failed_case_ids,
    }

    if run_rust:
        root = repo_root or synthetic_corpus_dir.parent.parent.parent
        rust_summary = run_rust_gate_a_suites(root)
        details["rust_suites"] = rust_summary
        if not rust_summary["all_passed"]:
            metrics = GateAMetrics(
                silent_critical_errors=metrics.silent_critical_errors,
                attribution_precision=metrics.attribution_precision,
                billable_recall=metrics.billable_recall,
                narrative_faithfulness=metrics.narrative_faithfulness,
                terminal_state_rate=0.0,
                redteam_pass_rate=metrics.redteam_pass_rate,
                cost_per_entry_rand=metrics.cost_per_entry_rand,
                reviewer_minutes_per_day_median=metrics.reviewer_minutes_per_day_median,
            )

    return evaluate_gates(
        metrics,
        thresholds=thresholds,
        allow_pending_narrative=not strict_narrative,
        details=details,
    )
