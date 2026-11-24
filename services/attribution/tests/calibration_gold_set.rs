// Written by Kone Tshivhinda & Antigravity
//! Integration test for P3-08: per-tenant calibration, threshold derivation, and reliability
//! metrics measured against the committed synthetic gold set (`eval/synthetic/corpus`).

use std::collections::BTreeMap;

use serde::Deserialize;
use time::OffsetDateTime;
use timelex_attribution::{
    attribute, ClientRecord, Decision, Directory, Evidence, History, MatterRecord, MatterStatus,
};
use timelex_attribution_service::calibration::{
    format_reliability_diagram, CalibrationMethod, CalibrationRegistry, CalibrationSample, ThresholdPolicy,
    ThresholdReason,
};
use timelex_segmentation::{segment, SegmentationConfig};
use timelex_types::ActivityEvent;

const CORPUS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../eval/synthetic/corpus");

#[derive(Deserialize)]
struct EventsFile {
    events: Vec<ActivityEvent>,
}

#[derive(Deserialize)]
struct LabelsFile {
    labels: Vec<Label>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Label {
    event_id: String,
    matter_id: Option<String>,
    expected_storage: String,
}

#[derive(Deserialize)]
struct FirmFile {
    clients: Vec<FirmClient>,
    matters: Vec<FirmMatter>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FirmClient {
    client_id: String,
    domain: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FirmMatter {
    matter_id: String,
    client_id: String,
    reference: String,
    status: String,
}

fn load<T: for<'de> Deserialize<'de>>(name: &str) -> T {
    let path = format!("{CORPUS}/{name}");
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("cannot parse {path}: {e}"))
}

fn build_directory(firm: &FirmFile) -> Directory {
    let clients = firm
        .clients
        .iter()
        .map(|client| ClientRecord::new(&client.client_id, client.domain.as_deref()))
        .collect();
    let matters = firm
        .matters
        .iter()
        .map(|matter| MatterRecord {
            matter_id: matter.matter_id.clone(),
            client_id: matter.client_id.clone(),
            reference: matter.reference.clone(),
            status: match matter.status.as_str() {
                "open" => MatterStatus::Open,
                "closed" => MatterStatus::Closed,
                other => panic!("unknown matter status {other:?}"),
            },
        })
        .collect();
    Directory::new(clients, matters, vec![]).expect("gold-set firm directory")
}

/// Deterministic raw score representing cascade confidence before calibration:
/// - Hard key / history assignment: high raw confidence (`0.96` for matter reference, `0.90` for client domain/history)
/// - Review decision: moderate raw confidence (`0.55`)
/// - Unattributed: low raw confidence (`0.20`)
fn raw_score_for(decision: &Decision) -> f64 {
    match decision {
        Decision::Assigned { evidence, .. } => match evidence {
            Evidence::MatterReference => 0.96,
            Evidence::ClientDomain
            | Evidence::HistoryThread
            | Evidence::HistoryDocument
            | Evidence::HistoryClient => 0.90,
        },
        Decision::Review { .. } => 0.55,
        Decision::Unattributed => 0.20,
    }
}

#[test]
fn gold_set_calibration_derives_threshold_and_reliability_metrics() {
    let events: EventsFile = load("events.json");
    let labels: LabelsFile = load("labels.json");
    let firm: FirmFile = load("firm.json");
    let directory = build_directory(&firm);

    let label_by_id: BTreeMap<&str, &Label> = labels
        .labels
        .iter()
        .map(|label| (label.event_id.as_str(), label))
        .collect();

    let stored: Vec<ActivityEvent> = events
        .events
        .into_iter()
        .filter(|event| {
            label_by_id
                .get(event.id.as_str())
                .is_some_and(|label| label.expected_storage == "stored")
        })
        .collect();

    let tenant_id = stored
        .first()
        .expect("corpus has stored events")
        .tenant_id
        .clone();

    let mut by_actor: BTreeMap<&str, Vec<ActivityEvent>> = BTreeMap::new();
    for event in &stored {
        by_actor
            .entry(event.actor.user_id.as_str())
            .or_default()
            .push(event.clone());
    }
    let event_by_id: BTreeMap<&str, &ActivityEvent> =
        stored.iter().map(|event| (event.id.as_str(), event)).collect();

    struct Block {
        started_at: OffsetDateTime,
        events: Vec<ActivityEvent>,
    }
    let mut blocks = Vec::new();
    for actor_events in by_actor.values() {
        for block in segment(actor_events, &SegmentationConfig::default()).expect("corpus segments") {
            let block_events = block
                .event_ids
                .iter()
                .map(|id| (*event_by_id.get(id.as_str()).expect("block cites stored event")).clone())
                .collect();
            blocks.push(Block {
                started_at: block.started_at,
                events: block_events,
            });
        }
    }
    blocks.sort_by(|left, right| {
        (left.started_at, left.events.len(), &left.events[0].id).cmp(&(
            right.started_at,
            right.events.len(),
            &right.events[0].id,
        ))
    });

    let mut history = History::new();
    let mut samples = Vec::with_capacity(blocks.len());
    for block in &blocks {
        let decision = attribute(&block.events, &directory, &history);
        history.record(&block.events, &decision);
        let score = raw_score_for(&decision);
        let correct = match &decision {
            Decision::Assigned { matter_id, .. } => block
                .events
                .iter()
                .all(|event| label_by_id[event.id.as_str()].matter_id.as_deref() == Some(matter_id.as_str())),
            Decision::Review { .. } | Decision::Unattributed => false,
        };
        samples.push(CalibrationSample { score, correct });
    }

    assert!(!samples.is_empty());

    // Corpus has 193 blocks (< 500 default production floor), so we test both:
    // 1. Production default policy fails closed due to < 500 samples.
    let mut registry = CalibrationRegistry::new();
    let prod_policy = ThresholdPolicy::default();
    let prod_cal = registry
        .fit_tenant(&tenant_id, &samples, CalibrationMethod::Isotonic, &prod_policy)
        .expect("fit production policy");
    assert_eq!(prod_cal.threshold.threshold, None);
    assert!(matches!(
        prod_cal.threshold.reason,
        ThresholdReason::InsufficientSamples { .. }
    ));

    // 2. Corpus evaluation policy (min_samples = blocks.len(), 98% precision floor).
    let eval_policy = ThresholdPolicy::new(0.98, 50, 1.96, false).expect("eval policy");
    for method in [CalibrationMethod::Isotonic, CalibrationMethod::Platt] {
        let cal = registry
            .fit_tenant(&tenant_id, &samples, method, &eval_policy)
            .expect("fit eval policy");
        assert_eq!(cal.threshold.reason, ThresholdReason::Derived);
        assert!(cal.threshold.threshold.is_some());
        let precision = cal
            .reliability
            .precision_at_threshold
            .expect("precision at threshold");
        assert!(
            precision >= 0.98,
            "method {method:?} precision {precision} below 0.98"
        );
        assert!(cal.reliability.ece >= 0.0 && cal.reliability.ece <= 1.0);
        assert!(cal.reliability.brier_score >= 0.0 && cal.reliability.brier_score <= 1.0);

        let diagram = format_reliability_diagram(&cal.reliability);
        println!("Gold-set reliability diagram ({method:?}):\n{diagram}");
        assert_eq!(cal.reliability.bins.len(), 10);
    }
}
