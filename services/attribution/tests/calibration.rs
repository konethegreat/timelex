// Written by Kone Tshivhinda & Antigravity
//! Unit tests for per-tenant calibration, threshold derivation, and reliability metrics (P3-08).

use timelex_attribution_service::calibration::{
    compute_reliability_metrics, derive_threshold, format_reliability_diagram, wilson_lower_bound,
    AutoPostDecision, CalibrationError, CalibrationMethod, CalibrationRegistry, CalibrationSample,
    Calibrator, IsotonicCalibrator, PlattCalibrator, ReviewGateReason, SamplingCheck, ThresholdPolicy,
    ThresholdReason,
};

#[test]
fn isotonic_enforces_monotonicity_and_handles_ties() {
    let samples = vec![
        CalibrationSample {
            score: 0.2,
            correct: false,
        },
        CalibrationSample {
            score: 0.2,
            correct: true,
        },
        CalibrationSample {
            score: 0.4,
            correct: true,
        },
        CalibrationSample {
            score: 0.6,
            correct: false,
        },
        CalibrationSample {
            score: 0.8,
            correct: true,
        },
        CalibrationSample {
            score: 0.95,
            correct: true,
        },
    ];

    let iso = IsotonicCalibrator::fit(&samples).expect("fit isotonic");
    let grid = [0.0, 0.2, 0.3, 0.4, 0.6, 0.7, 0.8, 0.95, 1.0];
    let mut prev = -1.0_f64;
    for s in grid {
        let p = iso.calibrate(s);
        assert!((0.0..=1.0).contains(&p), "probability out of bounds: {p}");
        assert!(p >= prev - 1e-12, "non-monotonic at {s}: {p} < {prev}");
        prev = p;
    }

    // Reversed input order must yield identical calibrated values.
    let mut reversed = samples;
    reversed.reverse();
    let iso_rev = IsotonicCalibrator::fit(&reversed).expect("fit reversed");
    for s in grid {
        assert!((iso.calibrate(s) - iso_rev.calibrate(s)).abs() < 1e-12);
    }
}

#[test]
fn platt_converges_on_separable_and_noisy_data() {
    let mut samples = Vec::new();
    for i in 0..40 {
        let s = i as f64 / 39.0;
        samples.push(CalibrationSample {
            score: s,
            correct: s >= 0.5,
        });
    }

    let platt = PlattCalibrator::fit(&samples).expect("fit platt");
    assert!(platt.slope() > 0.0, "expected positive slope on separable data");
    let low = platt.calibrate(0.1);
    let high = platt.calibrate(0.9);
    assert!(low < 0.25, "expected low probability at 0.1, got {low}");
    assert!(high > 0.75, "expected high probability at 0.9, got {high}");
}

#[test]
fn rejects_empty_and_invalid_samples() {
    assert_eq!(IsotonicCalibrator::fit(&[]), Err(CalibrationError::EmptySamples));
    assert_eq!(PlattCalibrator::fit(&[]), Err(CalibrationError::EmptySamples));
    assert!(matches!(
        IsotonicCalibrator::fit(&[CalibrationSample {
            score: 1.2,
            correct: true
        }]),
        Err(CalibrationError::InvalidScore { index: 0, .. })
    ));
    assert!(matches!(
        PlattCalibrator::fit(&[CalibrationSample {
            score: f64::NAN,
            correct: false
        }]),
        Err(CalibrationError::InvalidScore { index: 0, .. })
    ));
}

#[test]
fn threshold_derivation_respects_min_samples_and_precision_floor() {
    let probs = vec![0.4, 0.7, 0.9, 0.99];
    let labels = vec![false, true, true, true];

    // Insufficient samples fails closed.
    let strict_policy = ThresholdPolicy::default();
    let outcome = derive_threshold(&probs, &labels, &strict_policy).expect("derive");
    assert_eq!(outcome.threshold, None);
    assert_eq!(
        outcome.reason,
        ThresholdReason::InsufficientSamples {
            have: 4,
            required: 500
        }
    );

    // Lower min_samples with floor not met fails closed.
    let small_policy = ThresholdPolicy::new(0.98, 2, 1.96, false).expect("policy");
    let noisy_probs = vec![0.9, 0.9, 0.9];
    let noisy_labels = vec![true, false, true];
    let outcome = derive_threshold(&noisy_probs, &noisy_labels, &small_policy).expect("derive");
    assert_eq!(outcome.threshold, None);
    assert!(matches!(outcome.reason, ThresholdReason::FloorNotMet { .. }));
}

#[test]
fn threshold_derivation_picks_lowest_qualifying_threshold_to_maximize_recall() {
    let mut probs = Vec::new();
    let mut labels = Vec::new();

    // 10 low-score errors
    for _ in 0..10 {
        probs.push(0.2);
        labels.push(false);
    }
    // 100 mid-score positives (precision 1.0, Wilson lower bound > 0.96)
    // 200 high-score positives (total 300 positives, Wilson lower bound at 0.98 clears 0.98)
    for _ in 0..150 {
        probs.push(0.85);
        labels.push(true);
    }
    for _ in 0..150 {
        probs.push(0.99);
        labels.push(true);
    }

    let policy = ThresholdPolicy::new(0.98, 100, 1.96, true).expect("policy");
    let outcome = derive_threshold(&probs, &labels, &policy).expect("derive");
    assert_eq!(outcome.reason, ThresholdReason::Derived);
    assert_eq!(outcome.threshold, Some(0.85));
    assert_eq!(outcome.precision, Some(1.0));
    assert_eq!(outcome.recall, Some(1.0));
    assert!(outcome.wilson_lower.expect("wilson") >= 0.98);
}

#[test]
fn reliability_metrics_and_diagram_are_accurate() {
    let probs = vec![0.1, 0.1, 0.9, 0.9];
    let labels = vec![false, false, true, true];

    let metrics =
        compute_reliability_metrics(&probs, &labels, Some(0.5), 10, 1.96).expect("compute reliability");
    assert_eq!(metrics.sample_count, 4);
    assert_eq!(metrics.bin_count, 10);
    assert!((metrics.ece - 0.1).abs() < 1e-9);
    assert!((metrics.mce - 0.1).abs() < 1e-9);
    assert!((metrics.brier_score - 0.01).abs() < 1e-9);
    assert_eq!(metrics.precision_at_threshold, Some(1.0));
    assert_eq!(metrics.recall_at_threshold, Some(1.0));
    assert_eq!(metrics.auto_post_rate, Some(0.5));

    let diagram = format_reliability_diagram(&metrics);
    assert!(diagram.contains("| Bin | Range | Count |"));
    assert!(diagram.contains("ECE=0.1000"));
    assert!(!diagram.contains('\u{2014}'));
    assert!(!diagram.contains('\u{2013}'));
}

#[test]
fn per_tenant_registry_isolates_tenants_and_fails_closed() {
    let mut registry = CalibrationRegistry::new();
    let policy = ThresholdPolicy::new(0.98, 50, 1.96, false).expect("policy");

    // Tenant A: well-calibrated, high scores are accurate.
    let mut samples_a = Vec::new();
    for i in 0..200 {
        let score = if i < 20 { 0.3 } else { 0.92 };
        let correct = i >= 20;
        samples_a.push(CalibrationSample { score, correct });
    }

    // Tenant B: overconfident model (0.92 is frequently wrong).
    let mut samples_b = Vec::new();
    for i in 0..200 {
        let score = 0.92;
        let correct = i % 2 == 0;
        samples_b.push(CalibrationSample { score, correct });
    }

    registry
        .fit_tenant("tn_alpha0001", &samples_a, CalibrationMethod::Isotonic, &policy)
        .expect("fit tenant A");
    registry
        .fit_tenant("tn_beta00002", &samples_b, CalibrationMethod::Platt, &policy)
        .expect("fit tenant B");

    assert!(matches!(
        registry.evaluate("tn_alpha0001", 0.92),
        AutoPostDecision::AutoPost { .. }
    ));
    assert!(matches!(
        registry.evaluate("tn_beta00002", 0.92),
        AutoPostDecision::NeedsReview {
            reason: ReviewGateReason::NoDerivedThreshold,
            ..
        }
    ));
    assert!(matches!(
        registry.evaluate("tn_unknown99", 0.99),
        AutoPostDecision::NeedsReview {
            reason: ReviewGateReason::UncalibratedTenant,
            calibrated_probability: None,
            threshold: None,
        }
    ));
}

#[test]
fn rolling_sampling_audit_detects_demotion() {
    let pass_samples: Vec<CalibrationSample> = (0..100)
        .map(|i| CalibrationSample {
            score: 0.99,
            correct: i < 99,
        })
        .collect();
    assert!(matches!(
        CalibrationRegistry::check_rolling_sample(&pass_samples, 0.98, 50).expect("check"),
        SamplingCheck::Pass {
            sample_count: 100,
            ..
        }
    ));

    let fail_samples: Vec<CalibrationSample> = (0..100)
        .map(|i| CalibrationSample {
            score: 0.99,
            correct: i < 95,
        })
        .collect();
    assert!(matches!(
        CalibrationRegistry::check_rolling_sample(&fail_samples, 0.98, 50).expect("check"),
        SamplingCheck::Demote {
            sample_count: 100,
            ..
        }
    ));

    assert!(matches!(
        CalibrationRegistry::check_rolling_sample(&pass_samples[..10], 0.98, 50).expect("check"),
        SamplingCheck::InsufficientSamples {
            sample_count: 10,
            required: 50,
        }
    ));
}

#[test]
fn wilson_lower_bound_handles_zero_and_large_n() {
    assert_eq!(wilson_lower_bound(0, 0, 1.96), 0.0);
    let small = wilson_lower_bound(10, 10, 1.96);
    let large = wilson_lower_bound(500, 500, 1.96);
    assert!(small < 0.80, "10/10 should have wide CI: {small}");
    assert!(large > 0.99, "500/500 should clear 0.99: {large}");
}

#[test]
fn calibrator_enum_roundtrips_json() {
    let samples = vec![
        CalibrationSample {
            score: 0.2,
            correct: false,
        },
        CalibrationSample {
            score: 0.9,
            correct: true,
        },
    ];
    let cal = Calibrator::fit(CalibrationMethod::Platt, &samples).expect("fit");
    let json = serde_json::to_string(&cal).expect("serialize");
    let decoded: Calibrator = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded.method(), CalibrationMethod::Platt);
    assert!((cal.calibrate(0.5) - decoded.calibrate(0.5)).abs() < 1e-12);
}
