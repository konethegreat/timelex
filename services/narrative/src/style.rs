// Written by Kone Tshivhinda & Claude
//! Per-client narrative style configuration and validation (ADR-0031).

use crate::store::ClientStyle;

/// Supported per-client narrative tones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Formal,
    Concise,
    Detailed,
}

impl Tone {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "formal" => Some(Self::Formal),
            "concise" => Some(Self::Concise),
            "detailed" => Some(Self::Detailed),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Formal => "formal",
            Self::Concise => "concise",
            Self::Detailed => "detailed",
        }
    }
}

/// Resolved per-client style configuration used during rendering and validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientStyleConfig {
    pub tone: Tone,
    pub max_length: usize,
    pub prohibited_terms: Vec<String>,
    pub prefer_active_voice: bool,
}

impl Default for ClientStyleConfig {
    fn default() -> Self {
        Self {
            tone: Tone::Formal,
            max_length: 500,
            prohibited_terms: Vec::new(),
            prefer_active_voice: true,
        }
    }
}

impl From<&ClientStyle> for ClientStyleConfig {
    fn from(row: &ClientStyle) -> Self {
        Self {
            tone: Tone::parse(&row.tone).unwrap_or(Tone::Formal),
            max_length: usize::try_from(row.max_length).unwrap_or(500).clamp(40, 2000),
            prohibited_terms: row.prohibited_terms.clone(),
            prefer_active_voice: row.prefer_active_voice,
        }
    }
}

/// Result of checking a narrative candidate against per-client style rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleReport {
    pub passed: bool,
    pub violations: Vec<String>,
}

/// Check `text` against `style` rules (max length, prohibited terms, active voice).
pub fn check_style(text: &str, style: &ClientStyleConfig) -> StyleReport {
    let mut violations = Vec::new();
    let trimmed = text.trim();

    if trimmed.is_empty() {
        violations.push("narrative text must not be empty".to_owned());
    }

    let char_len = trimmed.chars().count();
    if char_len > style.max_length {
        violations.push(format!(
            "narrative length {char_len} exceeds client maxLength {}",
            style.max_length
        ));
    }

    for term in &style.prohibited_terms {
        let needle = term.trim();
        if !needle.is_empty() && contains_term_case_insensitive(trimmed, needle) {
            violations.push(format!("prohibited term present: '{needle}'"));
        }
    }

    if style.prefer_active_voice && has_passive_voice_marker(trimmed) {
        violations.push("passive voice detected while client prefers active voice".to_owned());
    }

    StyleReport {
        passed: violations.is_empty(),
        violations,
    }
}

/// Deterministically enforce `max_length` and whitespace normalisation on rendered text.
pub fn apply_style_constraints(text: &str, style: &ClientStyleConfig) -> String {
    let normalized: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let char_count = normalized.chars().count();
    if char_count <= style.max_length {
        return normalized;
    }
    let budget = style.max_length.saturating_sub(3);
    let mut prefix: String = normalized.chars().take(budget).collect();
    if let Some(last_space) = prefix.rfind(' ') {
        if last_space > 0 {
            prefix.truncate(last_space);
        }
    }
    let trimmed = prefix.trim_end_matches([',', ';', ':', ' ']);
    format!("{trimmed}...")
}

fn contains_term_case_insensitive(haystack: &str, needle: &str) -> bool {
    let h_lower = haystack.to_ascii_lowercase();
    let n_lower = needle.to_ascii_lowercase();
    let h_bytes = h_lower.as_bytes();
    let n_bytes = n_lower.as_bytes();
    if n_bytes.is_empty() || n_bytes.len() > h_bytes.len() {
        return false;
    }
    let mut start = 0;
    while let Some(pos) = h_lower[start..].find(&n_lower) {
        let abs = start + pos;
        let end = abs + n_bytes.len();
        let left_ok = abs == 0 || !h_bytes[abs - 1].is_ascii_alphanumeric();
        let right_ok = end == h_bytes.len() || !h_bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn has_passive_voice_marker(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    for window in words.windows(2) {
        if matches!(window[0], "was" | "were" | "been") && window[1].ends_with("ed") {
            return true;
        }
    }
    false
}
