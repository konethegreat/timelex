// Written by Kone Tshivhinda & Claude
//! Capture gap detector and capture health alerts (P2-08 / P2-09).
//!
//! Compares observed activity signals (calendar meetings, mail, calls, desktop focus) against
//! posted time intervals to surface unposted work, and monitors connector sync freshness,
//! consecutive failures, and subscription expiration to raise capture health alerts before time
//! is silently missed (Threat Model T9).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};
use timelex_types::{ActivityEvent, ActivityKind, SourceSystem};

use crate::error::StoreError;

/// Maximum number of activity signals accepted in a single gap check.
pub const MAX_SIGNALS_PER_CHECK: usize = 10_000;
/// Maximum number of posted intervals accepted in a single gap check.
pub const MAX_POSTED_PER_CHECK: usize = 10_000;
/// Maximum number of connectors evaluated in a single health check.
pub const MAX_CONNECTORS_PER_CHECK: usize = 256;

/// Default minimum uncovered duration to flag as an unposted gap (6 minutes = 1 billing unit).
pub const DEFAULT_MIN_GAP_SECONDS: i64 = 360;
/// Default maximum silence between captured signals before flagging capture silence (2 hours).
pub const DEFAULT_MAX_SILENCE_SECONDS: i64 = 7_200;
/// Default lookback window for `GET /v1/health/alerts` (24 hours).
pub const DEFAULT_HEALTH_LOOKBACK_SECONDS: i64 = 86_400;

/// An observed work signal interval to check for unposted time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivitySignal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub kind: ActivityKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<SourceSystem>,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub ended_at: OffsetDateTime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl From<&ActivityEvent> for ActivitySignal {
    fn from(event: &ActivityEvent) -> Self {
        Self {
            id: Some(event.id.clone()),
            kind: event.kind,
            source_system: Some(event.source.system),
            started_at: event.started_at,
            ended_at: event.ended_at,
            title: event.subject.as_ref().and_then(|s| s.title.clone()),
        }
    }
}

/// A posted or already-recorded time interval to subtract from observed activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PostedInterval {
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub ended_at: OffsetDateTime,
}

/// Thresholds controlling gap detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GapThresholds {
    /// Minimum uncovered duration (in whole seconds) before an unposted gap is reported.
    pub min_gap_duration: Duration,
    /// Optional maximum silence duration between captured signals in the window.
    pub max_silence_duration: Option<Duration>,
}

impl Default for GapThresholds {
    fn default() -> Self {
        Self {
            min_gap_duration: Duration::seconds(DEFAULT_MIN_GAP_SECONDS),
            max_silence_duration: Some(Duration::seconds(DEFAULT_MAX_SILENCE_SECONDS)),
        }
    }
}

/// Classification of a detected capture or posting gap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapKind {
    /// A calendar meeting or calendar-sourced event has uncovered time not matched by posted time.
    UnpostedCalendar,
    /// Another observed activity signal (email, call, document edit, manual) has uncovered time.
    UnpostedActivity,
    /// No activity signals were captured for at least `max_silence_duration` inside the window.
    CaptureSilence,
}

/// One detected gap in captured or posted time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GapFinding {
    pub kind: GapKind,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub ended_at: OffsetDateTime,
    pub duration_seconds: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Summary of gap detection across a time window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GapReport {
    #[serde(with = "time::serde::rfc3339")]
    pub window_start: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub window_end: OffsetDateTime,
    pub signal_count: usize,
    pub posted_count: usize,
    pub gaps: Vec<GapFinding>,
    /// Union duration (in seconds) of all unposted activity/calendar gaps.
    pub total_unposted_seconds: i64,
    /// Total duration (in seconds) of capture silence gaps.
    pub total_silence_seconds: i64,
}

/// Health state of one connector, provided by the store cursor table and/or external runner state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectorHealthInput {
    pub connector: String,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub last_cursor_updated_at: Option<OffsetDateTime>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub last_event_captured_at: Option<OffsetDateTime>,
    #[serde(default)]
    pub consecutive_failures: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub subscription_expires_at: Option<OffsetDateTime>,
}

/// Thresholds controlling capture health alert generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HealthThresholds {
    /// Age of a connector cursor before raising a warning `ConnectorStale` alert.
    pub stale_connector_after: Duration,
    /// Remaining subscription lifetime before raising `SubscriptionExpiring`.
    pub subscription_expiry_warning: Duration,
    /// Consecutive failures before raising a warning `ConnectorFailing` alert.
    pub consecutive_failure_warning: u32,
    /// Consecutive failures before escalating `ConnectorFailing` to critical.
    pub consecutive_failure_critical: u32,
    /// Minimum total unposted seconds before raising `CaptureGapDetected`.
    pub gap_alert_min_seconds: i64,
}

impl Default for HealthThresholds {
    fn default() -> Self {
        Self {
            stale_connector_after: Duration::hours(4),
            subscription_expiry_warning: Duration::hours(24),
            consecutive_failure_warning: 2,
            consecutive_failure_critical: 5,
            gap_alert_min_seconds: 1_800,
        }
    }
}

/// Severity of a capture health alert.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertSeverity {
    Info,
    Warning,
    Critical,
}

/// Kind of capture health alert.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertKind {
    SubscriptionExpired,
    SubscriptionExpiring,
    ConnectorFailing,
    ConnectorStale,
    CaptureGapDetected,
    CaptureSilenceDetected,
}

/// One actionable capture health alert.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureHealthAlert {
    pub kind: AlertKind,
    pub severity: AlertSeverity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector: Option<String>,
    pub message: String,
    #[serde(with = "time::serde::rfc3339")]
    pub detected_at: OffsetDateTime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric_seconds: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consecutive_failures: Option<u32>,
}

/// Aggregate capture health status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    Healthy,
    Degraded,
    Unhealthy,
}

/// Combined gap and health evaluation report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureHealthReport {
    pub status: HealthStatus,
    #[serde(with = "time::serde::rfc3339")]
    pub evaluated_at: OffsetDateTime,
    pub gap_report: GapReport,
    pub alerts: Vec<CaptureHealthAlert>,
}

/// Whole-second half-open interval `[start, end)` used internally for interval arithmetic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Span {
    start: i64,
    end: i64,
}

impl Span {
    fn clamp(start: OffsetDateTime, end: OffsetDateTime, w_start: i64, w_end: i64) -> Option<Self> {
        let s = start.unix_timestamp().max(w_start);
        let e = end.unix_timestamp().min(w_end);
        (e > s).then_some(Self { start: s, end: e })
    }

    fn len(self) -> i64 {
        self.end - self.start
    }
}

/// Merge overlapping or adjacent spans into sorted disjoint spans.
fn merge_spans(mut spans: Vec<Span>) -> Vec<Span> {
    if spans.is_empty() {
        return spans;
    }
    spans.sort_unstable();
    let mut merged = Vec::with_capacity(spans.len());
    let mut current = spans[0];
    for span in spans.into_iter().skip(1) {
        if span.start <= current.end {
            current.end = current.end.max(span.end);
        } else {
            merged.push(current);
            current = span;
        }
    }
    merged.push(current);
    merged
}

/// Subtract sorted disjoint `covered` spans from `target`, returning uncovered sub-spans.
fn subtract_spans(target: Span, covered: &[Span]) -> Vec<Span> {
    let mut result = Vec::new();
    let mut cursor = target.start;
    for cov in covered {
        if cov.end <= cursor {
            continue;
        }
        if cov.start >= target.end {
            break;
        }
        if cov.start > cursor {
            result.push(Span {
                start: cursor,
                end: cov.start.min(target.end),
            });
        }
        cursor = cursor.max(cov.end);
        if cursor >= target.end {
            break;
        }
    }
    if cursor < target.end {
        result.push(Span {
            start: cursor,
            end: target.end,
        });
    }
    result
}

fn ts(unix_seconds: i64) -> Result<OffsetDateTime, StoreError> {
    OffsetDateTime::from_unix_timestamp(unix_seconds)
        .map_err(|_| StoreError::Invalid("timestamp is out of supported range"))
}

fn is_calendar_signal(signal: &ActivitySignal) -> bool {
    signal.kind == ActivityKind::Meeting
        || matches!(
            signal.source_system,
            Some(SourceSystem::M365Calendar | SourceSystem::GoogleCalendar)
        )
}

/// Detect unposted activity/calendar gaps and capture silence gaps within `[window_start, window_end]`.
pub fn detect_gaps(
    window_start: OffsetDateTime,
    window_end: OffsetDateTime,
    signals: &[ActivitySignal],
    posted: &[PostedInterval],
    thresholds: GapThresholds,
) -> Result<GapReport, StoreError> {
    if window_end < window_start {
        return Err(StoreError::Invalid("windowEnd is before windowStart"));
    }
    if thresholds.min_gap_duration <= Duration::ZERO {
        return Err(StoreError::Invalid("minGapSeconds must be positive"));
    }
    if let Some(silence) = thresholds.max_silence_duration {
        if silence <= Duration::ZERO {
            return Err(StoreError::Invalid("maxSilenceSeconds must be positive"));
        }
    }
    if signals.len() > MAX_SIGNALS_PER_CHECK {
        return Err(StoreError::Invalid("too many activity signals for one gap check"));
    }
    if posted.len() > MAX_POSTED_PER_CHECK {
        return Err(StoreError::Invalid("too many posted intervals for one gap check"));
    }

    for signal in signals {
        if signal.ended_at < signal.started_at {
            return Err(StoreError::Invalid("signal endedAt is before startedAt"));
        }
    }
    for interval in posted {
        if interval.ended_at < interval.started_at {
            return Err(StoreError::Invalid("posted endedAt is before startedAt"));
        }
    }

    let w_start = window_start.unix_timestamp();
    let w_end = window_end.unix_timestamp();
    let min_gap_secs = thresholds.min_gap_duration.whole_seconds();

    let posted_spans: Vec<Span> = posted
        .iter()
        .filter_map(|p| Span::clamp(p.started_at, p.ended_at, w_start, w_end))
        .collect();
    let merged_posted = merge_spans(posted_spans);

    let mut clamped_signals: Vec<(&ActivitySignal, Span)> = signals
        .iter()
        .filter_map(|s| Span::clamp(s.started_at, s.ended_at, w_start, w_end).map(|sp| (s, sp)))
        .collect();
    clamped_signals.sort_by(|(a, sa), (b, sb)| {
        sa.start
            .cmp(&sb.start)
            .then_with(|| sa.end.cmp(&sb.end))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut gaps = Vec::new();
    let mut unposted_spans = Vec::new();

    for (signal, span) in &clamped_signals {
        let uncovered = subtract_spans(*span, &merged_posted);
        for seg in uncovered {
            if seg.len() >= min_gap_secs {
                unposted_spans.push(seg);
                gaps.push(GapFinding {
                    kind: if is_calendar_signal(signal) {
                        GapKind::UnpostedCalendar
                    } else {
                        GapKind::UnpostedActivity
                    },
                    started_at: ts(seg.start)?,
                    ended_at: ts(seg.end)?,
                    duration_seconds: seg.len(),
                    source_event_id: signal.id.clone(),
                    title: signal.title.clone(),
                });
            }
        }
    }

    let mut total_silence_seconds: i64 = 0;
    if let Some(max_silence) = thresholds.max_silence_duration {
        let silence_secs = max_silence.whole_seconds();
        let activity_spans: Vec<Span> = clamped_signals.iter().map(|(_, sp)| *sp).collect();
        let merged_activity = merge_spans(activity_spans);

        let mut silence_candidates = Vec::new();
        if merged_activity.is_empty() {
            if w_end - w_start >= silence_secs {
                silence_candidates.push(Span {
                    start: w_start,
                    end: w_end,
                });
            }
        } else {
            if merged_activity[0].start - w_start >= silence_secs {
                silence_candidates.push(Span {
                    start: w_start,
                    end: merged_activity[0].start,
                });
            }
            for pair in merged_activity.windows(2) {
                let gap_len = pair[1].start - pair[0].end;
                if gap_len >= silence_secs {
                    silence_candidates.push(Span {
                        start: pair[0].end,
                        end: pair[1].start,
                    });
                }
            }
            let last_end = merged_activity[merged_activity.len() - 1].end;
            if w_end - last_end >= silence_secs {
                silence_candidates.push(Span {
                    start: last_end,
                    end: w_end,
                });
            }
        }

        for seg in silence_candidates {
            total_silence_seconds += seg.len();
            gaps.push(GapFinding {
                kind: GapKind::CaptureSilence,
                started_at: ts(seg.start)?,
                ended_at: ts(seg.end)?,
                duration_seconds: seg.len(),
                source_event_id: None,
                title: None,
            });
        }
    }

    gaps.sort_by(|a, b| {
        a.started_at
            .cmp(&b.started_at)
            .then_with(|| a.ended_at.cmp(&b.ended_at))
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.source_event_id.cmp(&b.source_event_id))
    });

    let total_unposted_seconds = merge_spans(unposted_spans).into_iter().map(Span::len).sum();

    Ok(GapReport {
        window_start,
        window_end,
        signal_count: clamped_signals.len(),
        posted_count: merged_posted.len(),
        gaps,
        total_unposted_seconds,
        total_silence_seconds,
    })
}

/// Evaluate connector state and detected gaps to produce capture health alerts.
pub fn evaluate_health(
    now: OffsetDateTime,
    connectors: &[ConnectorHealthInput],
    gap_report: GapReport,
    thresholds: HealthThresholds,
) -> Result<CaptureHealthReport, StoreError> {
    if connectors.len() > MAX_CONNECTORS_PER_CHECK {
        return Err(StoreError::Invalid("too many connectors for one health check"));
    }
    if thresholds.stale_connector_after <= Duration::ZERO {
        return Err(StoreError::Invalid("staleConnectorAfterSeconds must be positive"));
    }
    if thresholds.subscription_expiry_warning <= Duration::ZERO {
        return Err(StoreError::Invalid(
            "subscriptionExpiryWarningSeconds must be positive",
        ));
    }
    if thresholds.consecutive_failure_warning == 0
        || thresholds.consecutive_failure_critical < thresholds.consecutive_failure_warning
    {
        return Err(StoreError::Invalid(
            "consecutive failure thresholds must be positive and critical >= warning",
        ));
    }
    if thresholds.gap_alert_min_seconds <= 0 {
        return Err(StoreError::Invalid("gapAlertMinSeconds must be positive"));
    }

    let mut alerts = Vec::new();
    let mut seen_connectors = BTreeSet::new();

    for conn in connectors {
        if !seen_connectors.insert(conn.connector.as_str()) {
            return Err(StoreError::Invalid("duplicate connector name in health check"));
        }
        if conn.connector.is_empty() || conn.connector.len() > 64 {
            return Err(StoreError::Invalid("connector name must be 1 to 64 characters"));
        }

        if let Some(expires_at) = conn.subscription_expires_at {
            let remaining = expires_at - now;
            if remaining <= Duration::ZERO {
                alerts.push(CaptureHealthAlert {
                    kind: AlertKind::SubscriptionExpired,
                    severity: AlertSeverity::Critical,
                    connector: Some(conn.connector.clone()),
                    message: format!(
                        "connector {} subscription expired; renewal required to prevent silent missed time",
                        conn.connector
                    ),
                    detected_at: now,
                    metric_seconds: Some(remaining.whole_seconds()),
                    consecutive_failures: None,
                });
            } else if remaining <= thresholds.subscription_expiry_warning {
                alerts.push(CaptureHealthAlert {
                    kind: AlertKind::SubscriptionExpiring,
                    severity: AlertSeverity::Warning,
                    connector: Some(conn.connector.clone()),
                    message: format!(
                        "connector {} subscription expires in {} seconds",
                        conn.connector,
                        remaining.whole_seconds()
                    ),
                    detected_at: now,
                    metric_seconds: Some(remaining.whole_seconds()),
                    consecutive_failures: None,
                });
            }
        }

        if conn.consecutive_failures >= thresholds.consecutive_failure_critical {
            alerts.push(CaptureHealthAlert {
                kind: AlertKind::ConnectorFailing,
                severity: AlertSeverity::Critical,
                connector: Some(conn.connector.clone()),
                message: format!(
                    "connector {} failed {} consecutive times",
                    conn.connector, conn.consecutive_failures
                ),
                detected_at: now,
                metric_seconds: None,
                consecutive_failures: Some(conn.consecutive_failures),
            });
        } else if conn.consecutive_failures >= thresholds.consecutive_failure_warning {
            alerts.push(CaptureHealthAlert {
                kind: AlertKind::ConnectorFailing,
                severity: AlertSeverity::Warning,
                connector: Some(conn.connector.clone()),
                message: format!(
                    "connector {} failed {} consecutive times",
                    conn.connector, conn.consecutive_failures
                ),
                detected_at: now,
                metric_seconds: None,
                consecutive_failures: Some(conn.consecutive_failures),
            });
        }

        match conn.last_cursor_updated_at {
            None => {
                alerts.push(CaptureHealthAlert {
                    kind: AlertKind::ConnectorStale,
                    severity: AlertSeverity::Warning,
                    connector: Some(conn.connector.clone()),
                    message: format!("connector {} has never completed a sync", conn.connector),
                    detected_at: now,
                    metric_seconds: None,
                    consecutive_failures: None,
                });
            }
            Some(updated_at) => {
                let age = now - updated_at;
                if age >= thresholds.stale_connector_after {
                    let critical_age = thresholds.stale_connector_after * 3;
                    let severity = if age >= critical_age {
                        AlertSeverity::Critical
                    } else {
                        AlertSeverity::Warning
                    };
                    alerts.push(CaptureHealthAlert {
                        kind: AlertKind::ConnectorStale,
                        severity,
                        connector: Some(conn.connector.clone()),
                        message: format!(
                            "connector {} has not advanced its cursor for {} seconds",
                            conn.connector,
                            age.whole_seconds()
                        ),
                        detected_at: now,
                        metric_seconds: Some(age.whole_seconds()),
                        consecutive_failures: None,
                    });
                }
            }
        }
    }

    if gap_report.total_unposted_seconds >= thresholds.gap_alert_min_seconds {
        let severity = if gap_report.total_unposted_seconds >= thresholds.gap_alert_min_seconds * 4 {
            AlertSeverity::Critical
        } else {
            AlertSeverity::Warning
        };
        alerts.push(CaptureHealthAlert {
            kind: AlertKind::CaptureGapDetected,
            severity,
            connector: None,
            message: format!(
                "detected {} seconds of unposted captured activity in window",
                gap_report.total_unposted_seconds
            ),
            detected_at: now,
            metric_seconds: Some(gap_report.total_unposted_seconds),
            consecutive_failures: None,
        });
    }

    if gap_report.total_silence_seconds > 0 {
        alerts.push(CaptureHealthAlert {
            kind: AlertKind::CaptureSilenceDetected,
            severity: AlertSeverity::Warning,
            connector: None,
            message: format!(
                "detected {} seconds of capture silence in window",
                gap_report.total_silence_seconds
            ),
            detected_at: now,
            metric_seconds: Some(gap_report.total_silence_seconds),
            consecutive_failures: None,
        });
    }

    alerts.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.connector.cmp(&b.connector))
    });

    let status = if alerts.iter().any(|a| a.severity == AlertSeverity::Critical) {
        HealthStatus::Unhealthy
    } else if alerts.iter().any(|a| a.severity == AlertSeverity::Warning) {
        HealthStatus::Degraded
    } else {
        HealthStatus::Healthy
    };

    Ok(CaptureHealthReport {
        status,
        evaluated_at: now,
        gap_report,
        alerts,
    })
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    fn sig(
        id: &str,
        kind: ActivityKind,
        source_system: Option<SourceSystem>,
        start: OffsetDateTime,
        end: OffsetDateTime,
    ) -> ActivitySignal {
        ActivitySignal {
            id: Some(id.to_owned()),
            kind,
            source_system,
            started_at: start,
            ended_at: end,
            title: Some(format!("title-{id}")),
        }
    }

    fn posted(start: OffsetDateTime, end: OffsetDateTime) -> PostedInterval {
        PostedInterval {
            started_at: start,
            ended_at: end,
        }
    }

    #[test]
    fn flags_seeded_unposted_calendar_and_activity_gaps() {
        let w_start = datetime!(2026-12-09 08:00:00 UTC);
        let w_end = datetime!(2026-12-09 12:00:00 UTC);

        let signals = vec![
            sig(
                "ae_1",
                ActivityKind::Meeting,
                Some(SourceSystem::M365Calendar),
                datetime!(2026-12-09 08:30:00 UTC),
                datetime!(2026-12-09 09:30:00 UTC),
            ),
            sig(
                "ae_2",
                ActivityKind::EmailSent,
                Some(SourceSystem::M365Mail),
                datetime!(2026-12-09 10:00:00 UTC),
                datetime!(2026-12-09 10:20:00 UTC),
            ),
            // Short 3-minute signal below 6-minute threshold: should not be flagged.
            sig(
                "ae_3",
                ActivityKind::EmailReceived,
                Some(SourceSystem::M365Mail),
                datetime!(2026-12-09 11:00:00 UTC),
                datetime!(2026-12-09 11:03:00 UTC),
            ),
        ];

        // Posted time covers the first 15 minutes of the meeting, leaving 45 minutes unposted,
        // and covers none of ae_2.
        let posted_list = vec![posted(
            datetime!(2026-12-09 08:30:00 UTC),
            datetime!(2026-12-09 08:45:00 UTC),
        )];

        let report = detect_gaps(w_start, w_end, &signals, &posted_list, GapThresholds::default()).unwrap();

        assert_eq!(report.signal_count, 3);
        assert_eq!(report.posted_count, 1);
        assert_eq!(report.total_unposted_seconds, 45 * 60 + 20 * 60);
        assert_eq!(report.total_silence_seconds, 0);
        assert_eq!(report.gaps.len(), 2);

        assert_eq!(report.gaps[0].kind, GapKind::UnpostedCalendar);
        assert_eq!(report.gaps[0].started_at, datetime!(2026-12-09 08:45:00 UTC));
        assert_eq!(report.gaps[0].ended_at, datetime!(2026-12-09 09:30:00 UTC));
        assert_eq!(report.gaps[0].duration_seconds, 45 * 60);
        assert_eq!(report.gaps[0].source_event_id.as_deref(), Some("ae_1"));

        assert_eq!(report.gaps[1].kind, GapKind::UnpostedActivity);
        assert_eq!(report.gaps[1].duration_seconds, 20 * 60);
        assert_eq!(report.gaps[1].source_event_id.as_deref(), Some("ae_2"));
    }

    #[test]
    fn splits_signal_around_posted_middle_and_respects_threshold() {
        let w_start = datetime!(2026-12-09 09:00:00 UTC);
        let w_end = datetime!(2026-12-09 11:00:00 UTC);
        let signals = vec![sig(
            "ae_split",
            ActivityKind::DocumentEdit,
            Some(SourceSystem::DesktopAgent),
            datetime!(2026-12-09 09:00:00 UTC),
            datetime!(2026-12-09 10:00:00 UTC),
        )];
        // Posted 09:04..09:40 -> leaves 4m before (below 6m threshold) and 20m after (above).
        let posted_list = vec![posted(
            datetime!(2026-12-09 09:04:00 UTC),
            datetime!(2026-12-09 09:40:00 UTC),
        )];

        let report = detect_gaps(
            w_start,
            w_end,
            &signals,
            &posted_list,
            GapThresholds {
                min_gap_duration: Duration::minutes(6),
                max_silence_duration: None,
            },
        )
        .unwrap();

        assert_eq!(report.gaps.len(), 1);
        assert_eq!(report.gaps[0].started_at, datetime!(2026-12-09 09:40:00 UTC));
        assert_eq!(report.gaps[0].ended_at, datetime!(2026-12-09 10:00:00 UTC));
        assert_eq!(report.gaps[0].duration_seconds, 20 * 60);
    }

    #[test]
    fn detects_capture_silence_between_signals_and_on_empty_window() {
        let w_start = datetime!(2026-12-09 08:00:00 UTC);
        let w_end = datetime!(2026-12-09 12:00:00 UTC);

        let empty_report = detect_gaps(w_start, w_end, &[], &[], GapThresholds::default()).unwrap();
        assert_eq!(empty_report.gaps.len(), 1);
        assert_eq!(empty_report.gaps[0].kind, GapKind::CaptureSilence);
        assert_eq!(empty_report.total_silence_seconds, 4 * 3600);

        let signals = vec![
            sig(
                "ae_a",
                ActivityKind::EmailSent,
                None,
                datetime!(2026-12-09 08:15:00 UTC),
                datetime!(2026-12-09 08:30:00 UTC),
            ),
            sig(
                "ae_b",
                ActivityKind::EmailSent,
                None,
                datetime!(2026-12-09 11:00:00 UTC),
                datetime!(2026-12-09 11:15:00 UTC),
            ),
        ];
        let report = detect_gaps(
            w_start,
            w_end,
            &signals,
            &[
                posted(
                    datetime!(2026-12-09 08:15:00 UTC),
                    datetime!(2026-12-09 08:30:00 UTC),
                ),
                posted(
                    datetime!(2026-12-09 11:00:00 UTC),
                    datetime!(2026-12-09 11:15:00 UTC),
                ),
            ],
            GapThresholds::default(),
        )
        .unwrap();

        assert_eq!(report.total_unposted_seconds, 0);
        assert_eq!(report.gaps.len(), 1);
        assert_eq!(report.gaps[0].kind, GapKind::CaptureSilence);
        assert_eq!(report.gaps[0].started_at, datetime!(2026-12-09 08:30:00 UTC));
        assert_eq!(report.gaps[0].ended_at, datetime!(2026-12-09 11:00:00 UTC));
    }

    #[test]
    fn rejects_invalid_inputs_and_overlaps_do_not_double_count() {
        let w_start = datetime!(2026-12-09 08:00:00 UTC);
        let w_end = datetime!(2026-12-09 10:00:00 UTC);

        assert!(detect_gaps(w_end, w_start, &[], &[], GapThresholds::default()).is_err());
        assert!(detect_gaps(
            w_start,
            w_end,
            &[],
            &[],
            GapThresholds {
                min_gap_duration: Duration::ZERO,
                max_silence_duration: None,
            }
        )
        .is_err());

        // Two overlapping unposted 30-minute signals covering the exact same 30 minutes.
        let signals = vec![
            sig(
                "ae_1",
                ActivityKind::Meeting,
                None,
                datetime!(2026-12-09 09:00:00 UTC),
                datetime!(2026-12-09 09:30:00 UTC),
            ),
            sig(
                "ae_2",
                ActivityKind::Call,
                None,
                datetime!(2026-12-09 09:00:00 UTC),
                datetime!(2026-12-09 09:30:00 UTC),
            ),
        ];
        let report = detect_gaps(
            w_start,
            w_end,
            &signals,
            &[],
            GapThresholds {
                min_gap_duration: Duration::minutes(6),
                max_silence_duration: None,
            },
        )
        .unwrap();
        assert_eq!(report.gaps.len(), 2);
        assert_eq!(report.total_unposted_seconds, 1800);
    }

    #[test]
    fn health_alerts_cover_healthy_degraded_and_critical_states() {
        let now = datetime!(2026-12-09 12:00:00 UTC);
        let clean_gap_report = GapReport {
            window_start: now - Duration::hours(4),
            window_end: now,
            signal_count: 1,
            posted_count: 1,
            gaps: vec![],
            total_unposted_seconds: 0,
            total_silence_seconds: 0,
        };

        let healthy = evaluate_health(
            now,
            &[ConnectorHealthInput {
                connector: "m365_mail".into(),
                last_cursor_updated_at: Some(now - Duration::minutes(15)),
                last_event_captured_at: Some(now - Duration::minutes(20)),
                consecutive_failures: 0,
                last_error: None,
                subscription_expires_at: Some(now + Duration::days(3)),
            }],
            clean_gap_report.clone(),
            HealthThresholds::default(),
        )
        .unwrap();
        assert_eq!(healthy.status, HealthStatus::Healthy);
        assert!(healthy.alerts.is_empty());

        let degraded = evaluate_health(
            now,
            &[ConnectorHealthInput {
                connector: "m365_mail".into(),
                last_cursor_updated_at: Some(now - Duration::hours(5)),
                last_event_captured_at: None,
                consecutive_failures: 2,
                last_error: Some("throttled".into()),
                subscription_expires_at: Some(now + Duration::hours(6)),
            }],
            clean_gap_report.clone(),
            HealthThresholds::default(),
        )
        .unwrap();
        assert_eq!(degraded.status, HealthStatus::Degraded);
        assert_eq!(degraded.alerts.len(), 3);
        assert!(degraded
            .alerts
            .iter()
            .all(|a| a.severity == AlertSeverity::Warning));

        let critical = evaluate_health(
            now,
            &[ConnectorHealthInput {
                connector: "m365_calendar".into(),
                last_cursor_updated_at: Some(now - Duration::hours(13)),
                last_event_captured_at: None,
                consecutive_failures: 5,
                last_error: Some("unauthorized".into()),
                subscription_expires_at: Some(now - Duration::minutes(10)),
            }],
            GapReport {
                total_unposted_seconds: 3600,
                total_silence_seconds: 7200,
                ..clean_gap_report
            },
            HealthThresholds::default(),
        )
        .unwrap();
        assert_eq!(critical.status, HealthStatus::Unhealthy);
        assert_eq!(critical.alerts[0].severity, AlertSeverity::Critical);
        assert!(critical
            .alerts
            .iter()
            .any(|a| a.kind == AlertKind::SubscriptionExpired));
        assert!(critical
            .alerts
            .iter()
            .any(|a| a.kind == AlertKind::CaptureGapDetected));
        assert!(critical
            .alerts
            .iter()
            .any(|a| a.kind == AlertKind::CaptureSilenceDetected));
    }
}
