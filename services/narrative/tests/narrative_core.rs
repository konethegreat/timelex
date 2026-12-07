// Written by Kone Tshivhinda & Claude
//! Comprehensive unit and adversarial tests for deterministic narrative templates,
//! per-client style configuration, and the strict number guard.

use time::OffsetDateTime;
use timelex_narrative_service::{
    check_number_guard, check_style, generate_narrative, render_deterministic_narrative, ActivityKind,
    ClientStyle, ClientStyleConfig, GuardEvidence, NarrativeInput, Tone,
};

fn base_input(kind: ActivityKind) -> NarrativeInput {
    NarrativeInput {
        matter_id: "MAT-2026-01".to_owned(),
        client_id: "CLI-001".to_owned(),
        activity_kind: kind,
        date: "2026-12-04".to_owned(),
        duration_seconds: 1080, // 0.3 h / 18 min
        cited_event_ids: vec!["evt-1".to_owned()],
        matter_reference: Some("MAT-2026-01".to_owned()),
        subject_title: Some("settlement agreement".to_owned()),
        document_title: Some("Settlement_Agreement_v2.docx".to_owned()),
        participants: vec!["J. Mokoena".to_owned(), "A. Patel".to_owned()],
        evidence_texts: vec!["Settlement_Agreement_v2.docx".to_owned()],
        template_key: None,
        candidate_text: None,
    }
}

fn base_evidence() -> GuardEvidence {
    GuardEvidence {
        cited_event_ids: vec!["evt-1".to_owned()],
        evidence_event_ids: vec!["evt-1".to_owned(), "evt-2".to_owned()],
        evidence_texts: vec![
            "Settlement agreement for R15,000.00 with 15% VAT and $250.50 filing fee.".to_owned(),
            "Clause 4.2 reviewed with 1 200 pages in bundle.".to_owned(),
        ],
        dates: vec!["2026-12-04".to_owned()],
        durations_seconds: vec![1080],
        allowed_units: vec![3],
    }
}

// ---------- Deterministic Template Tests ----------

#[test]
fn templates_are_byte_identical_across_repeated_calls_for_all_activity_kinds() {
    let kinds = [
        ActivityKind::EmailSent,
        ActivityKind::EmailReceived,
        ActivityKind::Meeting,
        ActivityKind::Call,
        ActivityKind::DocumentEdit,
        ActivityKind::DocumentView,
        ActivityKind::WebResearch,
        ActivityKind::DesktopFocus,
        ActivityKind::ManualEntry,
    ];
    let style = ClientStyleConfig::default();

    for kind in kinds {
        let input = base_input(kind);
        let first = render_deterministic_narrative(&input, &style, None);
        let second = render_deterministic_narrative(&input, &style, None);
        assert_eq!(
            first, second,
            "template output must be deterministic for {kind:?}"
        );
        assert!(!first.is_empty());

        let generated = generate_narrative(&input, &style, None);
        assert!(
            generated.guard_passed,
            "deterministic template failed guard: {:?}",
            generated.guard_report.violations
        );
        assert!(!generated.fallback_used);
        assert_eq!(generated.rendered_text, first);
    }
}

#[test]
fn custom_template_pattern_substitutes_all_placeholders_deterministically() {
    let input = base_input(ActivityKind::Call);
    let style = ClientStyleConfig {
        tone: Tone::Concise,
        max_length: 200,
        prohibited_terms: Vec::new(),
        prefer_active_voice: true,
    };
    let pattern =
        "{matter}: {activity} with {participants} on {date} for {duration} ({minutes}) re {subject}";
    let rendered = render_deterministic_narrative(&input, &style, Some(pattern));
    assert_eq!(
        rendered,
        "MAT-2026-01: call with J. Mokoena, A. Patel on 2026-12-04 for 0.3 h (18 min) re settlement agreement"
    );
}

// ---------- Per-Client Style Configuration Tests ----------

#[test]
fn client_style_conversion_and_tone_formatting_work() {
    let row = ClientStyle {
        client_id: "CLI-001".to_owned(),
        tone: "concise".to_owned(),
        max_length: 120,
        prohibited_terms: vec!["AI".to_owned(), "automated".to_owned()],
        prefer_active_voice: true,
        updated_at: OffsetDateTime::now_utc(),
    };
    let cfg = ClientStyleConfig::from(&row);
    assert_eq!(cfg.tone, Tone::Concise);
    assert_eq!(cfg.max_length, 120);
    assert!(cfg.prefer_active_voice);

    let concise = render_deterministic_narrative(&base_input(ActivityKind::Meeting), &cfg, None);
    let detailed_cfg = ClientStyleConfig {
        tone: Tone::Detailed,
        ..cfg.clone()
    };
    let detailed = render_deterministic_narrative(&base_input(ActivityKind::Meeting), &detailed_cfg, None);
    assert!(concise.len() < detailed.len());
    assert!(detailed.contains("MAT-2026-01"));
}

#[test]
fn style_checker_flags_prohibited_terms_passive_voice_and_max_length() {
    let style = ClientStyleConfig {
        tone: Tone::Formal,
        max_length: 50,
        prohibited_terms: vec!["leverage".to_owned(), "synergy".to_owned()],
        prefer_active_voice: true,
    };
    let text = "The settlement agreement was reviewed to leverage extra time beyond fifty characters.";
    let report = check_style(text, &style);
    assert!(!report.passed);
    assert!(report.violations.iter().any(|v| v.contains("maxLength")));
    assert!(report.violations.iter().any(|v| v.contains("leverage")));
    assert!(report.violations.iter().any(|v| v.contains("passive voice")));
}

#[test]
fn candidate_failing_guard_or_style_falls_back_to_deterministic_template() {
    let mut input = base_input(ActivityKind::Call);
    input.candidate_text = Some("Telephone conference with J. Mokoena for 2.5 h on 2026-12-04.".to_owned());
    let style = ClientStyleConfig::default();

    let generated = generate_narrative(&input, &style, None);
    assert!(!generated.guard_passed);
    assert!(generated.fallback_used);
    assert!(generated.rendered_text.contains("0.3 h"));
    assert!(!generated.rendered_text.contains("2.5 h"));
}

// ---------- Strict Number Guard & Adversarial Tests ----------

#[test]
fn guard_accepts_grounded_formatted_numbers_currencies_percentages_dates_and_punctuation() {
    let ev = base_evidence();
    let candidate = "[2026-12-04] Reviewed bundle (1,200 pages; clause 4.2) for ZAR 15\u{00a0}000.00 + 15% VAT and USD 250.50 (0:18 / 0.30 h / 3 units).";
    let report = check_number_guard(candidate, &ev);
    assert!(report.passed, "unexpected violations: {:?}", report.violations);
    assert!(report.checked_tokens >= 8);
}

#[test]
fn guard_accepts_equivalent_date_formats_for_grounded_iso_date() {
    let ev = base_evidence();
    for fmt_date in [
        "2026-12-04",
        "04/12/2026",
        "04.12.2026",
        "4 December 2026",
        "December 4, 2026",
    ] {
        let candidate = format!("Attended meeting on {fmt_date} (0.3 h).");
        let report = check_number_guard(&candidate, &ev);
        assert!(
            report.passed,
            "date format '{fmt_date}' should pass: {:?}",
            report.violations
        );
    }
}

#[test]
fn guard_rejects_injected_and_altered_numbers() {
    let ev = base_evidence();
    for bad in [
        "Reviewed bundle (1,201 pages) on 2026-12-04 (0.3 h).",
        "Reviewed clause 4.3 on 2026-12-04 (0.3 h).",
        "Attended meeting on 2026-12-04 (0.4 h).",
        "Attended 2nd meeting on 2026-12-04 (0.3 h).",
        "Attended meeting on 2026-12-05 (0.3 h).",
        "Reviewed +99 extra pages on 2026-12-04 (0.3 h).",
        "Reviewed -50 pages on 2026-12-04 (0.3 h).",
    ] {
        let report = check_number_guard(bad, &ev);
        assert!(
            !report.passed,
            "adversarial input should have been rejected: {bad}"
        );
    }
}

#[test]
fn guard_rejects_currency_and_percentage_type_confusion() {
    let ev = base_evidence();
    // '18' is grounded as minutes, and '3' as units, NOT as R18, $3, or 18%
    for bad in [
        "Charged R18 for call on 2026-12-04 (0.3 h).",
        "Charged $3 for call on 2026-12-04 (0.3 h).",
        "Applied 18% discount on 2026-12-04 (0.3 h).",
        "Billed EUR 15,000.00 on 2026-12-04 (0.3 h).",
    ] {
        let report = check_number_guard(bad, &ev);
        assert!(!report.passed, "currency/percentage confusion should fail: {bad}");
    }
}

#[test]
fn guard_rejects_unicode_digit_and_zero_width_spoofing() {
    let ev = base_evidence();
    let fullwidth = "Attended meeting for \u{ff12}.\u{ff15} h on 2026-12-04.";
    assert!(!check_number_guard(fullwidth, &ev).passed);

    let arabic_indic = "Reviewed \u{0665} pages on 2026-12-04.";
    assert!(!check_number_guard(arabic_indic, &ev).passed);

    let superscript = "Reviewed clause 4\u{00b2} on 2026-12-04.";
    assert!(!check_number_guard(superscript, &ev).passed);

    let zero_width = "Reviewed 1\u{200b}500 pages on 2026-12-04.";
    assert!(!check_number_guard(zero_width, &ev).passed);
}

#[test]
fn guard_rejects_missing_or_ungrounded_citations() {
    let mut ev = base_evidence();
    ev.cited_event_ids.clear();
    let missing = check_number_guard("Reviewed document on 2026-12-04 (0.3 h).", &ev);
    assert!(!missing.passed);

    ev.cited_event_ids = vec!["evt-999".to_owned()];
    let ungrounded = check_number_guard("Reviewed document on 2026-12-04 (0.3 h).", &ev);
    assert!(!ungrounded.passed);
}
