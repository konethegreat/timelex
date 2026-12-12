// Written by Kone Tshivhinda & Claude
//! Rust mirror of the narrative service contract in `contracts/openapi/narrative.v1.yaml`.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::ActivityKind;

/// Contract version implemented by the narrative mirror types.
pub const NARRATIVE_CONTRACT_VERSION: &str = "0.1.0";

/// Client tone preference for generated narratives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientTone {
    Formal,
    Concise,
    Detailed,
}

impl ClientTone {
    /// Canonical contract spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Formal => "formal",
            Self::Concise => "concise",
            Self::Detailed => "detailed",
        }
    }
}

/// Stored narrative template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NarrativeTemplate {
    pub id: String,
    pub activity_kind: ActivityKind,
    pub template_key: String,
    pub pattern: String,
    pub active: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// Request body for creating a narrative template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewNarrativeTemplate {
    pub activity_kind: ActivityKind,
    pub template_key: String,
    pub pattern: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
}

/// Per-client narrative style configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientStyle {
    pub client_id: String,
    pub tone: ClientTone,
    pub max_length: u32,
    pub prohibited_terms: Vec<String>,
    pub prefer_active_voice: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// Request body for upserting per-client narrative style configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PutClientStyle {
    pub tone: ClientTone,
    pub max_length: u32,
    pub prohibited_terms: Vec<String>,
    pub prefer_active_voice: bool,
}

/// Generated narrative record.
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

/// Request body for generating a deterministic or guarded narrative.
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

/// Request body for checking candidate narrative text against the number guard and style rules.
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

/// Response body for narrative guard and style checks.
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

    const TEMPLATE_V1_0: &str = include_str!("../../../contracts/examples/narrative-template.v1.0.json");
    const CLIENT_STYLE_V1_0: &str =
        include_str!("../../../contracts/examples/narrative-client-style.v1.0.json");
    const GENERATE_REQUEST_V1_0: &str =
        include_str!("../../../contracts/examples/narrative-generate-request.v1.0.json");
    const GENERATE_RESPONSE_V1_0: &str =
        include_str!("../../../contracts/examples/narrative-generate-response.v1.0.json");
    const CHECK_REQUEST_V1_0: &str =
        include_str!("../../../contracts/examples/narrative-check-request.v1.0.json");
    const CHECK_RESPONSE_V1_0: &str =
        include_str!("../../../contracts/examples/narrative-check-response.v1.0.json");

    fn assert_round_trip<T>(raw: &str)
    where
        T: serde::de::DeserializeOwned + Serialize,
    {
        let original: Value = serde_json::from_str(raw).expect("example is valid JSON");
        let typed: T = serde_json::from_str(raw).expect("example deserialises into Rust type");
        let back = serde_json::to_value(&typed).expect("Rust type serialises back to JSON");
        assert_eq!(back, original, "round trip must preserve every field");
    }

    #[test]
    fn narrative_examples_round_trip_through_rust_types() {
        assert_round_trip::<NarrativeTemplate>(TEMPLATE_V1_0);
        assert_round_trip::<ClientStyle>(CLIENT_STYLE_V1_0);
        assert_round_trip::<GenerateNarrativeRequest>(GENERATE_REQUEST_V1_0);
        assert_round_trip::<Narrative>(GENERATE_RESPONSE_V1_0);
        assert_round_trip::<CheckNarrativeRequest>(CHECK_REQUEST_V1_0);
        assert_round_trip::<CheckNarrativeResponse>(CHECK_RESPONSE_V1_0);
    }

    #[test]
    fn client_tone_has_contract_spelling() {
        for tone in [ClientTone::Formal, ClientTone::Concise, ClientTone::Detailed] {
            let json = serde_json::to_value(tone).unwrap();
            assert_eq!(json, Value::String(tone.as_str().into()));
        }
        assert!(serde_json::from_str::<ClientTone>("\"casual\"").is_err());
    }

    #[test]
    fn narrative_types_reject_missing_required_fields() {
        let mut template: Value = serde_json::from_str(TEMPLATE_V1_0).unwrap();
        template.as_object_mut().unwrap().remove("templateKey");
        assert!(serde_json::from_value::<NarrativeTemplate>(template).is_err());

        let mut generate_req: Value = serde_json::from_str(GENERATE_REQUEST_V1_0).unwrap();
        generate_req.as_object_mut().unwrap().remove("citedEventIds");
        assert!(serde_json::from_value::<GenerateNarrativeRequest>(generate_req).is_err());

        let mut check_resp: Value = serde_json::from_str(CHECK_RESPONSE_V1_0).unwrap();
        check_resp.as_object_mut().unwrap().remove("guardPassed");
        assert!(serde_json::from_value::<CheckNarrativeResponse>(check_resp).is_err());
    }

    #[test]
    fn narrative_types_ignore_unknown_fields_for_minor_compat() {
        let mut value: Value = serde_json::from_str(CHECK_RESPONSE_V1_0).unwrap();
        value["futureMetadata"] = Value::String("ignored".into());
        let parsed: CheckNarrativeResponse =
            serde_json::from_value(value).expect("unknown fields must be ignored");
        assert!(parsed.passed);
        assert!(parsed.guard_passed);
        assert!(parsed.style_passed);
    }
}
