// Written by Kone Tshivhinda & Claude
//! Rust mirror of the narrative service contract in `contracts/openapi/narrative.v1.yaml`.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::ActivityKind;

/// Contract version implemented by the narrative service (`narrative.v1.yaml`).
pub const NARRATIVE_CONTRACT_VERSION: &str = "0.1.0";

/// Supported per-client narrative tones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NarrativeTone {
    Formal,
    Concise,
    Detailed,
}

impl NarrativeTone {
    /// The contract's spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Formal => "formal",
            Self::Concise => "concise",
            Self::Detailed => "detailed",
        }
    }
}

/// Deterministic narrative template per activity kind.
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

/// Request payload to create a narrative template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewNarrativeTemplate {
    pub activity_kind: ActivityKind,
    pub template_key: String,
    pub pattern: String,
    #[serde(default = "default_true")]
    pub active: bool,
}

fn default_true() -> bool {
    true
}

/// Per-client narrative style and prohibited-wording rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientStyle {
    pub client_id: String,
    pub tone: NarrativeTone,
    pub max_length: u32,
    pub prohibited_terms: Vec<String>,
    pub prefer_active_voice: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// Request payload to upsert per-client narrative style config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PutClientStyle {
    pub tone: NarrativeTone,
    pub max_length: u32,
    pub prohibited_terms: Vec<String>,
    pub prefer_active_voice: bool,
}

/// Persisted narrative generated from attributed activity evidence.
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

/// Request payload for `POST /v1/narratives`.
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

/// Request payload for `POST /v1/narratives/check`.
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

/// Response payload for `POST /v1/narratives/check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckNarrativeResponse {
    pub passed: bool,
    pub guard_passed: bool,
    pub style_passed: bool,
    pub checked_tokens: usize,
    pub violations: Vec<String>,
    pub style_violations: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const OPENAPI_SPEC: &str = include_str!("../../../contracts/openapi/narrative.v1.yaml");
    const GENERATE_REQ: &str =
        include_str!("../../../contracts/examples/narrative-generate-request.v1.0.json");
    const GENERATE_RES: &str =
        include_str!("../../../contracts/examples/narrative-generate-response.v1.0.json");
    const CHECK_REQ: &str = include_str!("../../../contracts/examples/narrative-check-request.v1.0.json");
    const CHECK_RES: &str = include_str!("../../../contracts/examples/narrative-check-response.v1.0.json");
    const CLIENT_STYLE: &str = include_str!("../../../contracts/examples/narrative-client-style.v1.0.json");
    const TEMPLATE: &str = include_str!("../../../contracts/examples/narrative-template.v1.0.json");

    fn activity_kind_enum() -> Value {
        json!([
            "email_sent",
            "email_received",
            "meeting",
            "call",
            "document_edit",
            "document_view",
            "web_research",
            "desktop_focus",
            "manual_entry"
        ])
    }

    fn generate_request_validator() -> jsonschema::Validator {
        let schema = json!({
            "type": "object",
            "required": ["matterId", "clientId", "activityKind", "date", "durationSeconds", "citedEventIds"],
            "properties": {
                "matterId": { "type": "string", "minLength": 1, "maxLength": 64 },
                "clientId": { "type": "string", "minLength": 1, "maxLength": 64 },
                "activityKind": { "type": "string", "enum": activity_kind_enum() },
                "date": { "type": "string", "format": "date" },
                "durationSeconds": { "type": "integer", "minimum": 0 },
                "citedEventIds": { "type": "array", "minItems": 1, "items": { "type": "string" } },
                "matterReference": { "type": "string" },
                "subjectTitle": { "type": "string" },
                "documentTitle": { "type": "string" },
                "participants": { "type": "array", "items": { "type": "string" } },
                "evidenceTexts": { "type": "array", "items": { "type": "string" } },
                "templateKey": { "type": "string", "minLength": 1, "maxLength": 64 },
                "candidateText": { "type": "string", "minLength": 1, "maxLength": 2000 }
            }
        });
        jsonschema::validator_for(&schema).expect("generate request schema compiles")
    }

    fn narrative_validator() -> jsonschema::Validator {
        let schema = json!({
            "type": "object",
            "required": [
                "id",
                "matterId",
                "clientId",
                "templateKey",
                "renderedText",
                "citedEventIds",
                "guardPassed",
                "fallbackUsed",
                "createdAt"
            ],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "matterId": { "type": "string" },
                "clientId": { "type": "string" },
                "templateKey": { "type": "string" },
                "renderedText": { "type": "string" },
                "citedEventIds": { "type": "array", "items": { "type": "string" } },
                "guardPassed": { "type": "boolean" },
                "fallbackUsed": { "type": "boolean" },
                "createdAt": { "type": "string", "format": "date-time" }
            }
        });
        jsonschema::validator_for(&schema).expect("narrative schema compiles")
    }

    fn check_request_validator() -> jsonschema::Validator {
        let schema = json!({
            "type": "object",
            "required": ["candidateText", "citedEventIds", "evidenceEventIds"],
            "properties": {
                "candidateText": { "type": "string", "minLength": 1, "maxLength": 2000 },
                "citedEventIds": { "type": "array", "items": { "type": "string" } },
                "evidenceEventIds": { "type": "array", "items": { "type": "string" } },
                "evidenceTexts": { "type": "array", "items": { "type": "string" } },
                "dates": { "type": "array", "items": { "type": "string", "format": "date" } },
                "durationsSeconds": { "type": "array", "items": { "type": "integer", "minimum": 0 } },
                "allowedUnits": { "type": "array", "items": { "type": "integer", "minimum": 0 } },
                "clientId": { "type": "string", "minLength": 1, "maxLength": 64 }
            }
        });
        jsonschema::validator_for(&schema).expect("check request schema compiles")
    }

    fn check_response_validator() -> jsonschema::Validator {
        let schema = json!({
            "type": "object",
            "required": ["passed", "guardPassed", "stylePassed", "checkedTokens", "violations", "styleViolations"],
            "properties": {
                "passed": { "type": "boolean" },
                "guardPassed": { "type": "boolean" },
                "stylePassed": { "type": "boolean" },
                "checkedTokens": { "type": "integer", "minimum": 0 },
                "violations": { "type": "array", "items": { "type": "string" } },
                "styleViolations": { "type": "array", "items": { "type": "string" } }
            }
        });
        jsonschema::validator_for(&schema).expect("check response schema compiles")
    }

    fn client_style_validator() -> jsonschema::Validator {
        let schema = json!({
            "type": "object",
            "required": ["clientId", "tone", "maxLength", "prohibitedTerms", "preferActiveVoice", "updatedAt"],
            "properties": {
                "clientId": { "type": "string", "minLength": 1, "maxLength": 64 },
                "tone": { "type": "string", "enum": ["formal", "concise", "detailed"] },
                "maxLength": { "type": "integer", "minimum": 40, "maximum": 2000 },
                "prohibitedTerms": { "type": "array", "items": { "type": "string" } },
                "preferActiveVoice": { "type": "boolean" },
                "updatedAt": { "type": "string", "format": "date-time" }
            }
        });
        jsonschema::validator_for(&schema).expect("client style schema compiles")
    }

    fn template_validator() -> jsonschema::Validator {
        let schema = json!({
            "type": "object",
            "required": ["id", "activityKind", "templateKey", "pattern", "active", "createdAt", "updatedAt"],
            "properties": {
                "id": { "type": "string", "format": "uuid" },
                "activityKind": { "type": "string" },
                "templateKey": { "type": "string", "minLength": 1, "maxLength": 64 },
                "pattern": { "type": "string", "minLength": 1, "maxLength": 1000 },
                "active": { "type": "boolean" },
                "createdAt": { "type": "string", "format": "date-time" },
                "updatedAt": { "type": "string", "format": "date-time" }
            }
        });
        jsonschema::validator_for(&schema).expect("template schema compiles")
    }

    #[test]
    fn openapi_spec_declares_narrative_schemas_and_version() {
        assert!(OPENAPI_SPEC.contains(&format!("version: {NARRATIVE_CONTRACT_VERSION}")));
        for schema_name in [
            "NarrativeTemplate:",
            "NewNarrativeTemplate:",
            "ClientStyle:",
            "PutClientStyle:",
            "Narrative:",
            "GenerateNarrativeRequest:",
            "CheckNarrativeRequest:",
            "CheckNarrativeResponse:",
        ] {
            assert!(
                OPENAPI_SPEC.contains(schema_name),
                "narrative.v1.yaml missing schema {schema_name}"
            );
        }
    }

    #[test]
    fn golden_examples_round_trip_and_match_contract_schemas() {
        let gen_req_val: Value = serde_json::from_str(GENERATE_REQ).unwrap();
        assert!(generate_request_validator().is_valid(&gen_req_val));
        let gen_req: GenerateNarrativeRequest = serde_json::from_value(gen_req_val.clone()).unwrap();
        assert_eq!(gen_req.activity_kind, ActivityKind::DocumentEdit);
        assert_eq!(serde_json::to_value(&gen_req).unwrap(), gen_req_val);

        let gen_res_val: Value = serde_json::from_str(GENERATE_RES).unwrap();
        assert!(narrative_validator().is_valid(&gen_res_val));
        let gen_res: Narrative = serde_json::from_value(gen_res_val.clone()).unwrap();
        assert!(gen_res.guard_passed);
        assert!(!gen_res.fallback_used);
        assert_eq!(serde_json::to_value(&gen_res).unwrap(), gen_res_val);

        let check_req_val: Value = serde_json::from_str(CHECK_REQ).unwrap();
        assert!(check_request_validator().is_valid(&check_req_val));
        let check_req: CheckNarrativeRequest = serde_json::from_value(check_req_val.clone()).unwrap();
        assert_eq!(check_req.cited_event_ids, check_req.evidence_event_ids);
        assert_eq!(serde_json::to_value(&check_req).unwrap(), check_req_val);

        let check_res_val: Value = serde_json::from_str(CHECK_RES).unwrap();
        assert!(check_response_validator().is_valid(&check_res_val));
        let check_res: CheckNarrativeResponse = serde_json::from_value(check_res_val.clone()).unwrap();
        assert!(check_res.passed);
        assert_eq!(serde_json::to_value(&check_res).unwrap(), check_res_val);

        let style_val: Value = serde_json::from_str(CLIENT_STYLE).unwrap();
        assert!(client_style_validator().is_valid(&style_val));
        let style: ClientStyle = serde_json::from_value(style_val.clone()).unwrap();
        assert_eq!(style.tone, NarrativeTone::Formal);
        assert_eq!(serde_json::to_value(&style).unwrap(), style_val);

        let template_val: Value = serde_json::from_str(TEMPLATE).unwrap();
        assert!(template_validator().is_valid(&template_val));
        let template: NarrativeTemplate = serde_json::from_value(template_val.clone()).unwrap();
        assert!(template.active);
        assert_eq!(serde_json::to_value(&template).unwrap(), template_val);
    }

    #[test]
    fn every_tone_has_the_contract_spelling() {
        for tone in [
            NarrativeTone::Formal,
            NarrativeTone::Concise,
            NarrativeTone::Detailed,
        ] {
            assert_eq!(
                serde_json::to_value(tone).unwrap(),
                Value::String(tone.as_str().into())
            );
        }
    }

    #[test]
    fn schemas_and_rust_types_reject_invalid_narrative_payloads() {
        let mut bad_req: Value = serde_json::from_str(GENERATE_REQ).unwrap();
        bad_req["activityKind"] = Value::String("teleport".into());
        assert!(!generate_request_validator().is_valid(&bad_req));
        assert!(serde_json::from_value::<GenerateNarrativeRequest>(bad_req).is_err());

        let mut empty_citations: Value = serde_json::from_str(GENERATE_REQ).unwrap();
        empty_citations["citedEventIds"] = json!([]);
        assert!(!generate_request_validator().is_valid(&empty_citations));

        let mut bad_style: Value = serde_json::from_str(CLIENT_STYLE).unwrap();
        bad_style["tone"] = Value::String("casual".into());
        assert!(!client_style_validator().is_valid(&bad_style));
        assert!(serde_json::from_value::<ClientStyle>(bad_style).is_err());

        let mut short_max_len: Value = serde_json::from_str(CLIENT_STYLE).unwrap();
        short_max_len["maxLength"] = json!(10);
        assert!(!client_style_validator().is_valid(&short_max_len));

        let mut missing_guard: Value = serde_json::from_str(CHECK_RES).unwrap();
        missing_guard.as_object_mut().unwrap().remove("guardPassed");
        assert!(!check_response_validator().is_valid(&missing_guard));
        assert!(serde_json::from_value::<CheckNarrativeResponse>(missing_guard).is_err());
    }
}
