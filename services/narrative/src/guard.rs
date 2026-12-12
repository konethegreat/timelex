// Written by Kone Tshivhinda & Claude
//! Strict number guard for time-entry narratives (ADR-0031).
//!
//! Pure Rust, zero-regex, zero I/O. Every numeral, date, currency amount, percentage,
//! duration, and citation in a candidate narrative must be grounded in the cited evidence.

use std::collections::BTreeSet;

/// Evidence bundle against which a candidate narrative is verified.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuardEvidence {
    /// Event IDs cited by the candidate narrative.
    pub cited_event_ids: Vec<String>,
    /// Event IDs actually present in the underlying time block / evidence.
    pub evidence_event_ids: Vec<String>,
    /// Raw evidence strings (subjects, document titles, snippets, matter references).
    pub evidence_texts: Vec<String>,
    /// Grounded calendar dates in `YYYY-MM-DD` format.
    pub dates: Vec<String>,
    /// Grounded durations in whole seconds.
    pub durations_seconds: Vec<u64>,
    /// Grounded billing units (from `timelex-units`).
    pub allowed_units: Vec<u64>,
}

/// Result of running the strict number guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardReport {
    /// True only when zero violations were found.
    pub passed: bool,
    /// Number of numeric, date, and currency/percentage tokens inspected in candidate text.
    pub checked_tokens: usize,
    /// Human-readable descriptions of every violation.
    pub violations: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum GroundedToken {
    Number(String),
    Currency { currency: String, value: String },
    Percent(String),
    Date(String),
    DurationColon(String),
}

impl GroundedToken {
    fn describe(&self) -> String {
        match self {
            GroundedToken::Number(v) => format!("number '{v}'"),
            GroundedToken::Currency { currency, value } => {
                format!("currency '{currency} {value}'")
            }
            GroundedToken::Percent(v) => format!("percentage '{v}%'"),
            GroundedToken::Date(d) => format!("date '{d}'"),
            GroundedToken::DurationColon(d) => format!("duration '{d}'"),
        }
    }
}

/// Verify `candidate` against `evidence`.
pub fn check_number_guard(candidate: &str, evidence: &GuardEvidence) -> GuardReport {
    let mut violations = Vec::new();

    // 1. Citation completeness: at least one citation, and every citation must be in evidence.
    if evidence.cited_event_ids.is_empty() {
        violations.push("at least one citedEventId is required".to_owned());
    }
    let known_events: BTreeSet<&str> = evidence.evidence_event_ids.iter().map(String::as_str).collect();
    for cited in &evidence.cited_event_ids {
        if !known_events.contains(cited.as_str()) {
            violations.push(format!("ungrounded citation: '{cited}'"));
        }
    }

    // 2. Reject hidden/zero-width characters that can split or spoof numeric tokens.
    if contains_hidden_format_chars(candidate) {
        violations.push("hidden or zero-width formatting character in candidate text".to_owned());
    }

    // 3. Build the grounded token set from all evidence fields.
    let grounded = build_grounded_set(evidence);
    let grounded_non_ascii_numerics = collect_non_ascii_numerics(&evidence.evidence_texts);

    // 4. Reject any non-ASCII numeric characters (e.g. fullwidth digits, Arabic-Indic digits,
    // superscripts, or vulgar fractions) unless that exact character appears in evidence_texts.
    for ch in candidate.chars() {
        if !ch.is_ascii() && ch.is_numeric() && !grounded_non_ascii_numerics.contains(&ch) {
            violations.push(format!("ungrounded non-ASCII numeric character '{ch}'"));
        }
    }

    // 5. Scan candidate text for all numeric, date, currency, percentage, and colon tokens.
    let candidate_tokens = scan_tokens(candidate);
    let checked_tokens = candidate_tokens.len();

    for tok in &candidate_tokens {
        if !is_token_grounded(tok, &grounded) {
            violations.push(format!("ungrounded {}", tok.describe()));
        }
    }

    GuardReport {
        passed: violations.is_empty(),
        checked_tokens,
        violations,
    }
}

fn contains_hidden_format_chars(s: &str) -> bool {
    s.chars().any(|ch| {
        matches!(
            ch,
            '\u{00AD}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}'
        )
    })
}

fn collect_non_ascii_numerics(texts: &[String]) -> BTreeSet<char> {
    let mut set = BTreeSet::new();
    for text in texts {
        for ch in text.chars() {
            if !ch.is_ascii() && ch.is_numeric() {
                set.insert(ch);
            }
        }
    }
    set
}

fn is_token_grounded(tok: &GroundedToken, grounded: &BTreeSet<GroundedToken>) -> bool {
    if grounded.contains(tok) {
        return true;
    }
    match tok {
        // Allow a bare number if it matches the numeric value of a grounded currency/date/duration
        // only? NO: strict guard requires currency -> currency, percent -> percent, date -> date.
        // However, if evidence text had e.g. "1500" as a bare number and candidate writes "1,500",
        // both normalize to Number("1500").
        GroundedToken::Currency { currency, value } => {
            // Accept equivalent currency aliases (e.g. R <-> ZAR).
            if currency == "R" {
                grounded.contains(&GroundedToken::Currency {
                    currency: "ZAR".to_owned(),
                    value: value.clone(),
                })
            } else if currency == "ZAR" {
                grounded.contains(&GroundedToken::Currency {
                    currency: "R".to_owned(),
                    value: value.clone(),
                })
            } else {
                false
            }
        }
        _ => false,
    }
}

fn build_grounded_set(evidence: &GuardEvidence) -> BTreeSet<GroundedToken> {
    let mut set = BTreeSet::new();

    for text in &evidence.evidence_texts {
        for tok in scan_tokens(text) {
            set.insert(tok);
        }
    }

    for date in &evidence.dates {
        let trimmed = date.trim();
        if is_valid_iso_date(trimmed) {
            set.insert(GroundedToken::Date(trimmed.to_owned()));
            // Also allow the year/month/day components only as part of the Date token, NOT as bare
            // numbers, so "2026-12-04" does not allow inventing "2026" or "12" or "4" out of context.
        }
        for tok in scan_tokens(trimmed) {
            set.insert(tok);
        }
    }

    for &secs in &evidence.durations_seconds {
        set.insert(GroundedToken::Number(secs.to_string()));
        let mins_floor = secs / 60;
        let mins_round = (secs + 30) / 60;
        set.insert(GroundedToken::Number(mins_floor.to_string()));
        set.insert(GroundedToken::Number(mins_round.to_string()));

        let hours_1dp = format!("{:.1}", (secs as f64) / 3600.0);
        let hours_2dp = format!("{:.2}", (secs as f64) / 3600.0);
        set.insert(GroundedToken::Number(canonical_number(&hours_1dp)));
        set.insert(GroundedToken::Number(canonical_number(&hours_2dp)));

        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        set.insert(GroundedToken::DurationColon(format!("{h}:{m:02}")));
    }

    for &units in &evidence.allowed_units {
        set.insert(GroundedToken::Number(units.to_string()));
    }

    set
}

fn is_valid_iso_date(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let Ok(year) = s[0..4].parse::<u32>() else {
        return false;
    };
    let Ok(month) = s[5..7].parse::<u32>() else {
        return false;
    };
    let Ok(day) = s[8..10].parse::<u32>() else {
        return false;
    };
    (1900..=2100).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn month_from_name(word: &str) -> Option<u32> {
    match word.to_ascii_lowercase().as_str() {
        "january" | "jan" => Some(1),
        "february" | "feb" => Some(2),
        "march" | "mar" => Some(3),
        "april" | "apr" => Some(4),
        "may" => Some(5),
        "june" | "jun" => Some(6),
        "july" | "jul" => Some(7),
        "august" | "aug" => Some(8),
        "september" | "sep" | "sept" => Some(9),
        "october" | "oct" => Some(10),
        "november" | "nov" => Some(11),
        "december" | "dec" => Some(12),
        _ => None,
    }
}

/// Normalize a numeric string (e.g. "01,250.50" -> "1250.5", "0.30" -> "0.3", "-0.0" -> "0").
fn canonical_number(raw: &str) -> String {
    let (neg, rest) = if let Some(stripped) = raw.strip_prefix('-') {
        (true, stripped)
    } else if let Some(stripped) = raw.strip_prefix('+') {
        (false, stripped)
    } else {
        (false, raw)
    };

    let cleaned: String = rest.chars().filter(|&c| c.is_ascii_digit() || c == '.').collect();

    let (int_part, frac_part) = match cleaned.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (cleaned.as_str(), None),
    };

    let int_trimmed = int_part.trim_start_matches('0');
    let int_norm = if int_trimmed.is_empty() { "0" } else { int_trimmed };

    let frac_norm = frac_part
        .map(|f| f.trim_end_matches('0'))
        .filter(|f| !f.is_empty());

    let mut out = String::new();
    if neg && !(int_norm == "0" && frac_norm.is_none()) {
        out.push('-');
    }
    out.push_str(int_norm);
    if let Some(f) = frac_norm {
        out.push('.');
        out.push_str(f);
    }
    out
}

fn normalize_currency_prefix(raw: &str) -> Option<&'static str> {
    match raw {
        "R" | "ZAR" => Some("ZAR"),
        "$" | "USD" => Some("USD"),
        "€" | "EUR" => Some("EUR"),
        "£" | "GBP" => Some("GBP"),
        _ => None,
    }
}

/// Scan `input` into a deterministic list of grounded/candidate tokens.
fn scan_tokens(input: &str) -> Vec<GroundedToken> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let mut i = 0;

    while i < n {
        // A. Try ISO date YYYY-MM-DD
        if i + 10 <= n
            && chars[i..i + 4].iter().all(|c| c.is_ascii_digit())
            && chars[i + 4] == '-'
            && chars[i + 5..i + 7].iter().all(|c| c.is_ascii_digit())
            && chars[i + 7] == '-'
            && chars[i + 8..i + 10].iter().all(|c| c.is_ascii_digit())
        {
            let date_str: String = chars[i..i + 10].iter().collect();
            if is_valid_iso_date(&date_str) && is_boundary(&chars, i, i + 10) {
                tokens.push(GroundedToken::Date(date_str));
                i += 10;
                continue;
            }
        }

        // B. Try slash/dot numeric date DD/MM/YYYY or YYYY/MM/DD or DD.MM.YYYY
        if let Some((date_iso, end_idx)) = try_parse_delimited_date(&chars, i) {
            tokens.push(GroundedToken::Date(date_iso));
            i = end_idx;
            continue;
        }

        // C. Try month-name date: "4 December 2026" or "December 4, 2026"
        if let Some((date_iso, end_idx)) = try_parse_named_date(&chars, i) {
            tokens.push(GroundedToken::Date(date_iso));
            i = end_idx;
            continue;
        }

        // D. Try currency code/symbol followed by optional space and number: "ZAR 1,500.00", "R15 000.00", "$100", "-R50"
        if let Some((tok, end_idx)) = try_parse_currency_number(&chars, i) {
            tokens.push(tok);
            i = end_idx;
            continue;
        }

        // E. Try colon duration/time: "0:18", "12:30"
        if let Some((dur, end_idx)) = try_parse_colon_duration(&chars, i) {
            tokens.push(GroundedToken::DurationColon(dur));
            i = end_idx;
            continue;
        }

        // F. Try signed or unsigned number (with optional thousands grouping, decimal, or trailing %)
        if is_number_start(&chars, i) {
            if let Some((tok, end_idx)) = parse_number_or_percent(&chars, i) {
                tokens.push(tok);
                i = end_idx;
                continue;
            }
        }

        i += 1;
    }

    tokens
}

fn is_boundary(chars: &[char], start: usize, end: usize) -> bool {
    let left_ok = start == 0 || !chars[start - 1].is_ascii_alphanumeric();
    let right_ok = end >= chars.len() || !chars[end].is_ascii_alphanumeric();
    left_ok && right_ok
}

fn try_parse_delimited_date(chars: &[char], start: usize) -> Option<(String, usize)> {
    if start > 0 && chars[start - 1].is_ascii_alphanumeric() {
        return None;
    }
    let mut end = start;
    while end < chars.len() && (chars[end].is_ascii_digit() || chars[end] == '/' || chars[end] == '.') {
        end += 1;
    }
    let slice: String = chars[start..end].iter().collect();
    let sep = if slice.contains('/') {
        '/'
    } else if slice.matches('.').count() == 2 {
        '.'
    } else {
        return None;
    };
    let parts: Vec<&str> = slice.split(sep).collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    if end < chars.len() && chars[end].is_ascii_alphanumeric() {
        return None;
    }
    let (y, m, d) = if parts[0].len() == 4 {
        (
            parts[0].parse::<u32>().ok()?,
            parts[1].parse::<u32>().ok()?,
            parts[2].parse::<u32>().ok()?,
        )
    } else if parts[2].len() == 4 {
        (
            parts[2].parse::<u32>().ok()?,
            parts[1].parse::<u32>().ok()?,
            parts[0].parse::<u32>().ok()?,
        )
    } else {
        return None;
    };
    let iso = format!("{y:04}-{m:02}-{d:02}");
    if is_valid_iso_date(&iso) {
        Some((iso, end))
    } else {
        None
    }
}

fn try_parse_named_date(chars: &[char], start: usize) -> Option<(String, usize)> {
    if start > 0 && chars[start - 1].is_ascii_alphanumeric() {
        return None;
    }
    // Pattern 1: DD Month YYYY (e.g. "4 December 2026", "04 Dec 2026")
    if chars[start].is_ascii_digit() {
        let mut p = start;
        while p < chars.len() && chars[p].is_ascii_digit() {
            p += 1;
        }
        if p == start || p - start > 2 {
            return None;
        }
        let day: u32 = chars[start..p].iter().collect::<String>().parse().ok()?;
        while p < chars.len() && chars[p] == ' ' {
            p += 1;
        }
        let m_start = p;
        while p < chars.len() && chars[p].is_ascii_alphabetic() {
            p += 1;
        }
        let month_word: String = chars[m_start..p].iter().collect();
        let month = month_from_name(&month_word)?;
        if p < chars.len() && chars[p] == ',' {
            p += 1;
        }
        while p < chars.len() && chars[p] == ' ' {
            p += 1;
        }
        let y_start = p;
        while p < chars.len() && chars[p].is_ascii_digit() {
            p += 1;
        }
        if p - y_start != 4 {
            return None;
        }
        if p < chars.len() && chars[p].is_ascii_alphanumeric() {
            return None;
        }
        let year: u32 = chars[y_start..p].iter().collect::<String>().parse().ok()?;
        let iso = format!("{year:04}-{month:02}-{day:02}");
        if is_valid_iso_date(&iso) {
            return Some((iso, p));
        }
    }

    // Pattern 2: Month DD, YYYY (e.g. "December 4, 2026")
    if chars[start].is_ascii_alphabetic() {
        let mut p = start;
        while p < chars.len() && chars[p].is_ascii_alphabetic() {
            p += 1;
        }
        let month_word: String = chars[start..p].iter().collect();
        let month = month_from_name(&month_word)?;
        while p < chars.len() && chars[p] == ' ' {
            p += 1;
        }
        let d_start = p;
        while p < chars.len() && chars[p].is_ascii_digit() {
            p += 1;
        }
        if p == d_start || p - d_start > 2 {
            return None;
        }
        let day: u32 = chars[d_start..p].iter().collect::<String>().parse().ok()?;
        if p < chars.len() && chars[p] == ',' {
            p += 1;
        }
        while p < chars.len() && chars[p] == ' ' {
            p += 1;
        }
        let y_start = p;
        while p < chars.len() && chars[p].is_ascii_digit() {
            p += 1;
        }
        if p - y_start != 4 {
            return None;
        }
        if p < chars.len() && chars[p].is_ascii_alphanumeric() {
            return None;
        }
        let year: u32 = chars[y_start..p].iter().collect::<String>().parse().ok()?;
        let iso = format!("{year:04}-{month:02}-{day:02}");
        if is_valid_iso_date(&iso) {
            return Some((iso, p));
        }
    }

    None
}

fn try_parse_currency_number(chars: &[char], start: usize) -> Option<(GroundedToken, usize)> {
    let mut p = start;
    let mut neg = false;
    if chars[p] == '-' {
        if p > 0 && chars[p - 1].is_ascii_alphanumeric() {
            return None;
        }
        neg = true;
        p += 1;
    }
    if p >= chars.len() {
        return None;
    }

    let currency = if matches!(chars[p], '$' | '€' | '£') {
        let c = chars[p].to_string();
        p += 1;
        normalize_currency_prefix(&c)?
    } else if chars[p] == 'R' && (p == 0 || !chars[p - 1].is_ascii_alphanumeric()) {
        // Check "ZAR" or "R" followed by digit or space+digit
        if p + 3 <= chars.len() && chars[p..p + 3] == ['R', 'A', 'N'] {
            return None;
        }
        p += 1;
        "ZAR"
    } else if p + 3 <= chars.len()
        && chars[p].is_ascii_uppercase()
        && chars[p + 1].is_ascii_uppercase()
        && chars[p + 2].is_ascii_uppercase()
        && (p == 0 || !chars[p - 1].is_ascii_alphanumeric())
    {
        let code: String = chars[p..p + 3].iter().collect();
        let norm = normalize_currency_prefix(&code)?;
        p += 3;
        norm
    } else {
        return None;
    };

    while p < chars.len() && matches!(chars[p], ' ' | '\u{00A0}') {
        p += 1;
    }
    if p < chars.len() && chars[p] == '-' && !neg {
        neg = true;
        p += 1;
    }
    if p >= chars.len() || !chars[p].is_ascii_digit() {
        return None;
    }
    let (num_str, end_idx) = consume_grouped_number(chars, p)?;
    let mut full = String::new();
    if neg {
        full.push('-');
    }
    full.push_str(&num_str);
    Some((
        GroundedToken::Currency {
            currency: currency.to_owned(),
            value: canonical_number(&full),
        },
        end_idx,
    ))
}

fn try_parse_colon_duration(chars: &[char], start: usize) -> Option<(String, usize)> {
    if start > 0 && chars[start - 1].is_ascii_alphanumeric() {
        return None;
    }
    if !chars[start].is_ascii_digit() {
        return None;
    }
    let mut p = start;
    while p < chars.len() && chars[p].is_ascii_digit() {
        p += 1;
    }
    if p >= chars.len() || chars[p] != ':' {
        return None;
    }
    p += 1;
    let m_start = p;
    while p < chars.len() && chars[p].is_ascii_digit() {
        p += 1;
    }
    if p - m_start != 2 {
        return None;
    }
    if p < chars.len() && chars[p].is_ascii_alphanumeric() {
        return None;
    }
    let dur: String = chars[start..p].iter().collect();
    Some((dur, p))
}

fn is_number_start(chars: &[char], i: usize) -> bool {
    if chars[i].is_ascii_digit() {
        return true;
    }
    if matches!(chars[i], '-' | '+')
        && i + 1 < chars.len()
        && chars[i + 1].is_ascii_digit()
        && (i == 0 || !chars[i - 1].is_ascii_alphanumeric())
    {
        return true;
    }
    false
}

fn parse_number_or_percent(chars: &[char], start: usize) -> Option<(GroundedToken, usize)> {
    let mut p = start;
    let mut sign = None;
    if matches!(chars[p], '-' | '+') {
        sign = Some(chars[p]);
        p += 1;
    }
    let (num_str, mut end_idx) = consume_grouped_number(chars, p)?;
    let mut full = String::new();
    if let Some(s) = sign {
        full.push(s);
    }
    full.push_str(&num_str);
    let norm = canonical_number(&full);

    // Check for optional whitespace + '%'
    let mut q = end_idx;
    while q < chars.len() && matches!(chars[q], ' ' | '\u{00A0}') {
        q += 1;
    }
    if q < chars.len() && chars[q] == '%' {
        end_idx = q + 1;
        return Some((GroundedToken::Percent(norm), end_idx));
    }

    // Consume ordinal suffix like 'st', 'nd', 'rd', 'th' if attached so '1st' -> Number('1').
    if end_idx + 2 <= chars.len() {
        let suf: String = chars[end_idx..end_idx + 2]
            .iter()
            .collect::<String>()
            .to_ascii_lowercase();
        if matches!(suf.as_str(), "st" | "nd" | "rd" | "th")
            && (end_idx + 2 == chars.len() || !chars[end_idx + 2].is_ascii_alphanumeric())
        {
            end_idx += 2;
        }
    }

    Some((GroundedToken::Number(norm), end_idx))
}

/// Consume a number with optional thousands grouping (`,` or space/NBSP followed by exactly 3 digits)
/// and an optional decimal fraction (`.digits`).
fn consume_grouped_number(chars: &[char], start: usize) -> Option<(String, usize)> {
    if start >= chars.len() || !chars[start].is_ascii_digit() {
        return None;
    }
    let mut p = start;
    let mut out = String::new();
    while p < chars.len() && chars[p].is_ascii_digit() {
        out.push(chars[p]);
        p += 1;
    }

    // Thousands grouping: `,ddd` or ` ddd` or `\u{00A0}ddd` not followed by another digit.
    loop {
        if p + 4 <= chars.len()
            && matches!(chars[p], ',' | ' ' | '\u{00A0}')
            && chars[p + 1].is_ascii_digit()
            && chars[p + 2].is_ascii_digit()
            && chars[p + 3].is_ascii_digit()
            && (p + 4 == chars.len() || !chars[p + 4].is_ascii_digit())
        {
            out.push(chars[p + 1]);
            out.push(chars[p + 2]);
            out.push(chars[p + 3]);
            p += 4;
        } else {
            break;
        }
    }

    // Optional decimal part
    if p + 1 < chars.len() && chars[p] == '.' && chars[p + 1].is_ascii_digit() {
        out.push('.');
        p += 1;
        while p < chars.len() && chars[p].is_ascii_digit() {
            out.push(chars[p]);
            p += 1;
        }
    }

    Some((out, p))
}
