// Written by Kone Tshivhinda & Claude
//! Deterministic narrative templates and guarded generation (ADR-0031).

use crate::guard::{check_number_guard, GuardEvidence, GuardReport};
use crate::style::{apply_style_constraints, check_style, ClientStyleConfig, StyleReport, Tone};

/// Activity kinds supported by deterministic templates and `narrative.v1.yaml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    EmailSent,
    EmailReceived,
    Meeting,
    Call,
    DocumentEdit,
    DocumentView,
    WebResearch,
    DesktopFocus,
    ManualEntry,
}

impl ActivityKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "email_sent" => Some(Self::EmailSent),
            "email_received" => Some(Self::EmailReceived),
            "meeting" => Some(Self::Meeting),
            "call" => Some(Self::Call),
            "document_edit" => Some(Self::DocumentEdit),
            "document_view" => Some(Self::DocumentView),
            "web_research" => Some(Self::WebResearch),
            "desktop_focus" => Some(Self::DesktopFocus),
            "manual_entry" => Some(Self::ManualEntry),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::EmailSent => "email_sent",
            Self::EmailReceived => "email_received",
            Self::Meeting => "meeting",
            Self::Call => "call",
            Self::DocumentEdit => "document_edit",
            Self::DocumentView => "document_view",
            Self::WebResearch => "web_research",
            Self::DesktopFocus => "desktop_focus",
            Self::ManualEntry => "manual_entry",
        }
    }

    pub fn default_template_key(self) -> &'static str {
        match self {
            Self::EmailSent => "default.email_sent",
            Self::EmailReceived => "default.email_received",
            Self::Meeting => "default.meeting",
            Self::Call => "default.call",
            Self::DocumentEdit => "default.document_edit",
            Self::DocumentView => "default.document_view",
            Self::WebResearch => "default.web_research",
            Self::DesktopFocus => "default.desktop_focus",
            Self::ManualEntry => "default.manual_entry",
        }
    }
}

/// Structured input for rendering or guarding a narrative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NarrativeInput {
    pub matter_id: String,
    pub client_id: String,
    pub activity_kind: ActivityKind,
    pub date: String,
    pub duration_seconds: u64,
    pub cited_event_ids: Vec<String>,
    pub matter_reference: Option<String>,
    pub subject_title: Option<String>,
    pub document_title: Option<String>,
    pub participants: Vec<String>,
    pub evidence_texts: Vec<String>,
    pub template_key: Option<String>,
    pub candidate_text: Option<String>,
}

/// Output of deterministic template rendering + optional candidate guarding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedNarrative {
    pub template_key: String,
    pub rendered_text: String,
    pub guard_passed: bool,
    pub fallback_used: bool,
    pub guard_report: GuardReport,
    pub style_report: StyleReport,
}

/// Format duration in decimal hours (1 decimal place, e.g. `0.3 h`).
fn format_hours(duration_seconds: u64) -> String {
    let hours = (duration_seconds as f64) / 3600.0;
    format!("{hours:.1} h")
}

/// Render a deterministic narrative from `input`, `style`, and an optional custom `pattern`.
///
/// Identical inputs always produce byte-for-byte identical output.
pub fn render_deterministic_narrative(
    input: &NarrativeInput,
    style: &ClientStyleConfig,
    custom_pattern: Option<&str>,
) -> String {
    let duration_label = format_hours(input.duration_seconds);
    let mins_label = format!("{} min", (input.duration_seconds + 30) / 60);
    let participants_label = if input.participants.is_empty() {
        String::new()
    } else {
        input.participants.join(", ")
    };
    let subject_label = input
        .subject_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("matter correspondence");
    let document_label = input
        .document_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("matter documentation");
    let matter_label = input
        .matter_reference
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(input.matter_id.as_str());

    let raw = if let Some(pattern) = custom_pattern {
        pattern
            .replace("{date}", &input.date)
            .replace("{duration}", &duration_label)
            .replace("{hours}", &duration_label)
            .replace("{minutes}", &mins_label)
            .replace("{participants}", &participants_label)
            .replace("{subject}", subject_label)
            .replace("{document}", document_label)
            .replace("{matter}", matter_label)
            .replace("{activity}", input.activity_kind.as_str())
    } else {
        render_builtin_template(
            input,
            style,
            &duration_label,
            &participants_label,
            subject_label,
            document_label,
            matter_label,
        )
    };

    apply_style_constraints(&raw, style)
}

fn render_builtin_template(
    input: &NarrativeInput,
    style: &ClientStyleConfig,
    duration_label: &str,
    participants_label: &str,
    subject_label: &str,
    document_label: &str,
    matter_label: &str,
) -> String {
    let with_participants = if participants_label.is_empty() {
        String::new()
    } else {
        format!(" with {participants_label}")
    };

    let verb_phrase = match (input.activity_kind, style.prefer_active_voice) {
        (ActivityKind::EmailSent, true) => {
            format!("Sent correspondence{with_participants} regarding {subject_label}")
        }
        (ActivityKind::EmailSent, false) => {
            format!("Correspondence{with_participants} sent regarding {subject_label}")
        }
        (ActivityKind::EmailReceived, true) => {
            format!("Reviewed correspondence{with_participants} regarding {subject_label}")
        }
        (ActivityKind::EmailReceived, false) => {
            format!("Correspondence{with_participants} received and reviewed regarding {subject_label}")
        }
        (ActivityKind::Meeting, true) => {
            format!("Attended meeting{with_participants} regarding {subject_label}")
        }
        (ActivityKind::Meeting, false) => {
            format!("Meeting{with_participants} attended regarding {subject_label}")
        }
        (ActivityKind::Call, true) => {
            format!("Conducted telephone conference{with_participants} regarding {subject_label}")
        }
        (ActivityKind::Call, false) => {
            format!("Telephone conference{with_participants} conducted regarding {subject_label}")
        }
        (ActivityKind::DocumentEdit, true) => format!("Drafted and revised {document_label}"),
        (ActivityKind::DocumentEdit, false) => format!("Drafting and revision of {document_label}"),
        (ActivityKind::DocumentView, true) => format!("Reviewed {document_label}"),
        (ActivityKind::DocumentView, false) => format!("Review of {document_label}"),
        (ActivityKind::WebResearch, true) => format!("Conducted legal research regarding {subject_label}"),
        (ActivityKind::WebResearch, false) => format!("Legal research conducted regarding {subject_label}"),
        (ActivityKind::DesktopFocus, true) => format!("Worked on {document_label}"),
        (ActivityKind::DesktopFocus, false) => format!("Work performed on {document_label}"),
        (ActivityKind::ManualEntry, true) => format!("Recorded work on {subject_label}"),
        (ActivityKind::ManualEntry, false) => format!("Work recorded on {subject_label}"),
    };

    match style.tone {
        Tone::Concise => format!("{verb_phrase} ({duration_label})."),
        Tone::Formal => format!("{verb_phrase} on {date} ({duration_label}).", date = input.date),
        Tone::Detailed => format!(
            "{verb_phrase} for matter {matter_label} on {date} ({duration_label}).",
            date = input.date
        ),
    }
}

/// Generate a narrative: validate `candidate_text` if supplied, falling back to the
/// deterministic template whenever the number guard or style check fails.
pub fn generate_narrative(
    input: &NarrativeInput,
    style: &ClientStyleConfig,
    custom_pattern: Option<&str>,
) -> GeneratedNarrative {
    let template_key = input
        .template_key
        .clone()
        .unwrap_or_else(|| input.activity_kind.default_template_key().to_owned());

    let deterministic_text = render_deterministic_narrative(input, style, custom_pattern);

    let mut evidence_texts = input.evidence_texts.clone();
    if let Some(s) = &input.subject_title {
        evidence_texts.push(s.clone());
    }
    if let Some(d) = &input.document_title {
        evidence_texts.push(d.clone());
    }
    if let Some(m) = &input.matter_reference {
        evidence_texts.push(m.clone());
    }
    evidence_texts.push(input.matter_id.clone());
    evidence_texts.extend(input.participants.iter().cloned());

    let evidence = GuardEvidence {
        cited_event_ids: input.cited_event_ids.clone(),
        evidence_event_ids: input.cited_event_ids.clone(),
        evidence_texts,
        dates: vec![input.date.clone()],
        durations_seconds: vec![input.duration_seconds],
        allowed_units: Vec::new(),
    };

    if let Some(candidate) = input
        .candidate_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let guard_report = check_number_guard(candidate, &evidence);
        let style_report = check_style(candidate, style);
        if guard_report.passed && style_report.passed {
            return GeneratedNarrative {
                template_key,
                rendered_text: candidate.to_owned(),
                guard_passed: true,
                fallback_used: false,
                guard_report,
                style_report,
            };
        }
        return GeneratedNarrative {
            template_key,
            rendered_text: deterministic_text,
            guard_passed: guard_report.passed,
            fallback_used: true,
            guard_report,
            style_report,
        };
    }

    let guard_report = check_number_guard(&deterministic_text, &evidence);
    let style_report = check_style(&deterministic_text, style);
    GeneratedNarrative {
        template_key,
        rendered_text: deterministic_text,
        guard_passed: guard_report.passed,
        fallback_used: false,
        guard_report,
        style_report,
    }
}
