// Written by Kone Tshivhinda & Claude
//! Rust mirror of the narrative service contracts in `contracts/openapi/narrative.v1.yaml`.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::ActivityKind;

/// Contract version of `contracts/openapi/narrative.v1.yaml`.
pub const NARRATIVE_CONTRACT_VERSION: &str = "0.1.0";

/// Supported per-client narrative tones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NarrativeTone {
    Formal,
    Concise,
    Detailed,
}

/// A firm's deterministic narrative template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrativeTemplate {
    pub id: String,
    pub activity_kind: String,
    pub template_key: String,
    pub pattern: String,
    pub active: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// Request body for `POST /v1/templates`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewNarrativeTemplate {
    pub activity_kind: ActivityKind,
    pub template_key: String,
    pub pattern: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
}

/// Per-client narrative style and prohibited-wording configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientStyle {
    pub client_id: String,
    pub tone: NarrativeTone,
    pub max_length: i32,
    pub prohibited_terms: Vec<String>,
    pub prefer_active_voice: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// Request body for `PUT /v1/client-styles/{clientId}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PutClientStyle {
    pub tone: NarrativeTone,
    pub max_length: i32,
    pub prohibited_terms: Vec<String>,
    pub prefer_active_voice: bool,
}

/// Request body for `POST /v1/narratives`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateNarrativeRequest {
    pub matter_id: String,
    pub client_id: String,
    pub activity_kind: ActivityKind,
    pub date: String,
    pub duration_seconds: u64,
    pub cited_event_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matter_reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_title: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub participants: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_texts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_text: Option<String>,
}

/// Persisted narrative returned by `GET /v1/narratives` and `POST /v1/narratives`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Narrative {
    pub id: String,
    pub matter_id: String,
    pub client_id: String,
    pub template_key: String,
    pub rendered_text: String,
    pub cited_event_ids: Vec<String>,
    pub guard_passed: bool,
    pub fallback_used: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// Request body for `POST /v1/narratives/check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckNarrativeRequest {
    pub candidate_text: String,
    pub cited_event_ids: Vec<String>,
    pub evidence_event_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_texts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dates: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub durations_seconds: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_units: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

/// Response body for `POST /v1/narratives/check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckNarrativeResponse {
    pub passed: bool,
    pub guard_passed: bool,
    pub style_passed: bool,
    pub checked_tokens: u64,
    pub violations: Vec<String>,
    pub style_violations: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const GENERATE_REQUEST: &str =
        include_str!("../../../contracts/examples/narrative-generate-request.v1.0.json");
    const GENERATE_RESPONSE: &str =
        include_str!("../../../contracts/examples/narrative-generate-response.v1.0.json");
    const CHECK_REQUEST: &str = include_str!("../../../contracts/examples/narrative-check-request.v1.0.json");
    const CHECK_RESPONSE: &str =
        include_str!("../../../contracts/examples/narrative-check-response.v1.0.json");

    #[test]
    fn generate_request_example_round_trips() {
        let req: GenerateNarrativeRequest =
            serde_json::from_str(GENERATE_REQUEST).expect("generate request deserialises");
        assert_eq!(req.matter_id, "mt_demo0001");
        assert_eq!(req.client_id, "cl_demo0001");
        assert_eq!(req.activity_kind, ActivityKind::EmailSent);
        assert_eq!(req.duration_seconds, 480);
        assert_eq!(req.cited_event_ids.len(), 1);

        let back = serde_json::to_value(&req).unwrap();
        let original: Value = serde_json::from_str(GENERATE_REQUEST).unwrap();
        assert_eq!(back, original, "round trip must preserve fields");
    }

    #[test]
    fn generate_response_example_round_trips() {
        let narrative: Narrative =
            serde_json::from_str(GENERATE_RESPONSE).expect("generate response deserialises");
        assert_eq!(narrative.matter_id, "mt_demo0001");
        assert_eq!(narrative.template_key, "default.email_sent");
        assert!(narrative.guard_passed);
        assert!(!narrative.fallback_used);

        let back = serde_json::to_value(&narrative).unwrap();
        let original: Value = serde_json::from_str(GENERATE_RESPONSE).unwrap();
        assert_eq!(back, original, "round trip must preserve fields");
    }

    #[test]
    fn check_request_example_round_trips() {
        let req: CheckNarrativeRequest =
            serde_json::from_str(CHECK_REQUEST).expect("check request deserialises");
        assert_eq!(req.cited_event_ids, req.evidence_event_ids);
        assert_eq!(req.durations_seconds, vec![480]);
        assert_eq!(req.allowed_units, vec![2]);
        assert_eq!(req.client_id.as_deref(), Some("cl_demo0001"));

        let back = serde_json::to_value(&req).unwrap();
        let original: Value = serde_json::from_str(CHECK_REQUEST).unwrap();
        assert_eq!(back, original, "round trip must preserve fields");
    }

    #[test]
    fn check_response_example_round_trips() {
        let resp: CheckNarrativeResponse =
            serde_json::from_str(CHECK_RESPONSE).expect("check response deserialises");
        assert!(resp.passed);
        assert!(resp.guard_passed);
        assert!(resp.style_passed);
        assert_eq!(resp.checked_tokens, 4);
        assert!(resp.violations.is_empty());
        assert!(resp.style_violations.is_empty());

        let back = serde_json::to_value(&resp).unwrap();
        let original: Value = serde_json::from_str(CHECK_RESPONSE).unwrap();
        assert_eq!(back, original, "round trip must preserve fields");
    }

    #[test]
    fn invalid_activity_kind_and_missing_required_fields_are_rejected() {
        let mut bad_kind: Value = serde_json::from_str(GENERATE_REQUEST).unwrap();
        bad_kind["activityKind"] = Value::String("teleport".into());
        assert!(serde_json::from_value::<GenerateNarrativeRequest>(bad_kind).is_err());

        let mut missing_matter: Value = serde_json::from_str(GENERATE_REQUEST).unwrap();
        missing_matter.as_object_mut().unwrap().remove("matterId");
        assert!(serde_json::from_value::<GenerateNarrativeRequest>(missing_matter).is_err());

        let mut missing_candidate: Value = serde_json::from_str(CHECK_REQUEST).unwrap();
        missing_candidate.as_object_mut().unwrap().remove("candidateText");
        assert!(serde_json::from_value::<CheckNarrativeRequest>(missing_candidate).is_err());

        let mut missing_guard: Value = serde_json::from_str(GENERATE_RESPONSE).unwrap();
        missing_guard.as_object_mut().unwrap().remove("guardPassed");
        assert!(serde_json::from_value::<Narrative>(missing_guard).is_err());
    }

    #[test]
    fn narrative_tone_matches_openapi_enum_values() {
        for (tone, expected) in [
            (NarrativeTone::Formal, "formal"),
            (NarrativeTone::Concise, "concise"),
            (NarrativeTone::Detailed, "detailed"),
        ] {
            assert_eq!(
                serde_json::to_value(tone).unwrap(),
                Value::String(expected.into())
            );
        }
    }
}
