// Written by Kone Tshivhinda & Antigravity
//! Per-tenant confidence calibration, threshold derivation, and reliability metrics (P3-08).
//!
//! Raw model confidence is not a calibrated probability (research 04). Each tenant's auto-post
//! threshold is derived from labelled outcomes (accepted vs corrected entries) using isotonic
//! regression (Pool Adjacent Violators) or Platt scaling, gated by a precision floor and a Wilson
//! confidence interval lower bound (AUTONOMY.md).
//!
//! If a tenant has too few labelled samples or no threshold clears the precision floor, derivation
//! fails closed (`threshold: None`) and every proposal routes to human review.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// Default precision floor from Gate A and AUTONOMY.md (98%).
pub const DEFAULT_PRECISION_FLOOR: f64 = 0.98;

/// Default minimum reviewed samples before auto-post threshold derivation (AUTONOMY.md).
pub const DEFAULT_MIN_SAMPLES: usize = 500;

/// Default 95% two-sided normal quantile for Wilson score lower bound.
pub const DEFAULT_CONFIDENCE_Z: f64 = 1.96;

/// Default number of equal-width bins in a reliability diagram.
pub const DEFAULT_BIN_COUNT: usize = 10;

/// One labelled outcome used to fit or evaluate calibration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CalibrationSample {
    /// Raw confidence score in `[0.0, 1.0]`.
    pub score: f64,
    /// Whether the proposed attribution matched the confirmed ground-truth matter.
    pub correct: bool,
}

/// Supported calibration algorithms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationMethod {
    Isotonic,
    Platt,
}

/// Errors returned when fitting calibration, validating policies, or computing metrics.
#[derive(Debug, Clone, PartialEq)]
pub enum CalibrationError {
    EmptySamples,
    InvalidScore { index: usize, score: f64 },
    InvalidPolicy(&'static str),
    InvalidBinCount(usize),
    EmptyTenantId,
    LengthMismatch { probs: usize, labels: usize },
}

impl fmt::Display for CalibrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptySamples => write!(f, "calibration requires at least one sample"),
            Self::InvalidScore { index, score } => {
                write!(
                    f,
                    "sample {index} has invalid score {score}: expected finite value in [0.0, 1.0]"
                )
            }
            Self::InvalidPolicy(msg) => write!(f, "invalid threshold policy: {msg}"),
            Self::InvalidBinCount(bins) => write!(f, "bin count must be at least 1, got {bins}"),
            Self::EmptyTenantId => write!(f, "tenant_id must not be empty"),
            Self::LengthMismatch { probs, labels } => {
                write!(
                    f,
                    "probability count ({probs}) does not match label count ({labels})"
                )
            }
        }
    }
}

impl std::error::Error for CalibrationError {}

fn validate_samples(samples: &[CalibrationSample]) -> Result<(), CalibrationError> {
    if samples.is_empty() {
        return Err(CalibrationError::EmptySamples);
    }
    for (index, sample) in samples.iter().enumerate() {
        if !sample.score.is_finite() || !(0.0..=1.0).contains(&sample.score) {
            return Err(CalibrationError::InvalidScore {
                index,
                score: sample.score,
            });
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct IsotonicBlock {
    min_score: f64,
    max_score: f64,
    probability: f64,
    count: usize,
}

/// Non-parametric monotonic calibrator fitted with the Pool Adjacent Violators Algorithm (PAVA).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IsotonicCalibrator {
    blocks: Vec<IsotonicBlock>,
}

impl IsotonicCalibrator {
    /// Fit an isotonic regression calibrator from labelled samples.
    pub fn fit(samples: &[CalibrationSample]) -> Result<Self, CalibrationError> {
        validate_samples(samples)?;

        let mut sorted = samples.to_vec();
        sorted.sort_by(|left, right| left.score.total_cmp(&right.score));

        // Group identical scores first so tie ordering never affects the fitted curve.
        struct AccumBlock {
            min_score: f64,
            max_score: f64,
            sum_y: f64,
            count: usize,
        }

        let mut blocks: Vec<AccumBlock> = Vec::new();
        for sample in sorted {
            let y = if sample.correct { 1.0 } else { 0.0 };
            if let Some(last) = blocks.last_mut() {
                if (last.max_score - sample.score).abs() <= f64::EPSILON {
                    last.sum_y += y;
                    last.count += 1;
                    continue;
                }
            }
            blocks.push(AccumBlock {
                min_score: sample.score,
                max_score: sample.score,
                sum_y: y,
                count: 1,
            });

            while blocks.len() >= 2 {
                let len = blocks.len();
                let prev_mean = blocks[len - 2].sum_y / blocks[len - 2].count as f64;
                let curr_mean = blocks[len - 1].sum_y / blocks[len - 1].count as f64;
                if prev_mean > curr_mean {
                    let curr = blocks.pop().expect("len >= 2");
                    let prev = blocks.last_mut().expect("len >= 1");
                    prev.max_score = curr.max_score;
                    prev.sum_y += curr.sum_y;
                    prev.count += curr.count;
                } else {
                    break;
                }
            }
        }

        let fitted = blocks
            .into_iter()
            .map(|b| IsotonicBlock {
                min_score: b.min_score,
                max_score: b.max_score,
                probability: (b.sum_y / b.count as f64).clamp(0.0, 1.0),
                count: b.count,
            })
            .collect();

        Ok(Self { blocks: fitted })
    }

    /// Map a raw score in `[0.0, 1.0]` to a calibrated probability in `[0.0, 1.0]`.
    pub fn calibrate(&self, raw_score: f64) -> f64 {
        if !raw_score.is_finite() {
            return 0.0;
        }
        let s = raw_score.clamp(0.0, 1.0);
        let Some(first) = self.blocks.first() else {
            return 0.0;
        };
        if s <= first.min_score {
            return first.probability;
        }
        let Some(last) = self.blocks.last() else {
            return 0.0;
        };
        if s >= last.max_score {
            return last.probability;
        }

        for window in self.blocks.windows(2) {
            let left = &window[0];
            let right = &window[1];
            if s >= left.min_score && s <= left.max_score {
                return left.probability;
            }
            if s > left.max_score && s < right.min_score {
                let span = right.min_score - left.max_score;
                if span <= f64::EPSILON {
                    return right.probability;
                }
                let t = (s - left.max_score) / span;
                return (left.probability + t * (right.probability - left.probability)).clamp(0.0, 1.0);
            }
        }

        last.probability
    }
}

/// Parametric logistic calibrator (Platt scaling) with Lin-Lin-Weng target smoothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlattCalibrator {
    slope: f64,
    intercept: f64,
}

fn sigmoid(z: f64) -> f64 {
    if z >= 0.0 {
        let ez = (-z).exp();
        1.0 / (1.0 + ez)
    } else {
        let ez = z.exp();
        ez / (1.0 + ez)
    }
}

impl PlattCalibrator {
    /// Fit a logistic calibrator `P(correct | score) = sigmoid(slope * score + intercept)`.
    pub fn fit(samples: &[CalibrationSample]) -> Result<Self, CalibrationError> {
        validate_samples(samples)?;

        let n_pos = samples.iter().filter(|s| s.correct).count() as f64;
        let n_neg = samples.iter().filter(|s| !s.correct).count() as f64;

        // Lin, Lin & Weng (2007) target smoothing prevents divergence on separable data.
        let t_pos = (n_pos + 1.0) / (n_pos + 2.0);
        let t_neg = 1.0 / (n_neg + 2.0);

        let mut slope = 0.0_f64;
        let mut intercept = ((n_pos + 1.0) / (n_neg + 1.0)).ln();
        let l2 = 1e-6_f64;

        for _ in 0..100 {
            let mut g_w = l2 * slope;
            let mut g_b = 0.0_f64;
            let mut h_ww = l2;
            let mut h_wb = 0.0_f64;
            let mut h_bb = 1e-9_f64;

            for sample in samples {
                let target = if sample.correct { t_pos } else { t_neg };
                let p = sigmoid(slope * sample.score + intercept);
                let diff = p - target;
                let weight = (p * (1.0 - p)).max(1e-12);

                g_w += diff * sample.score;
                g_b += diff;
                h_ww += weight * sample.score * sample.score;
                h_wb += weight * sample.score;
                h_bb += weight;
            }

            let det = h_ww * h_bb - h_wb * h_wb;
            if det.abs() < 1e-15 {
                break;
            }
            let step_w = (h_bb * g_w - h_wb * g_b) / det;
            let step_b = (-h_wb * g_w + h_ww * g_b) / det;

            slope -= step_w;
            intercept -= step_b;

            if step_w.abs() < 1e-9 && step_b.abs() < 1e-9 {
                break;
            }
        }

        Ok(Self { slope, intercept })
    }

    /// Map a raw score in `[0.0, 1.0]` to a calibrated probability in `[0.0, 1.0]`.
    pub fn calibrate(&self, raw_score: f64) -> f64 {
        if !raw_score.is_finite() {
            return 0.0;
        }
        let s = raw_score.clamp(0.0, 1.0);
        sigmoid(self.slope * s + self.intercept).clamp(0.0, 1.0)
    }

    /// Fitted logistic slope.
    pub fn slope(&self) -> f64 {
        self.slope
    }

    /// Fitted logistic intercept.
    pub fn intercept(&self) -> f64 {
        self.intercept
    }
}

/// Fitted calibrator wrapping either isotonic regression or Platt scaling.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum Calibrator {
    Isotonic(IsotonicCalibrator),
    Platt(PlattCalibrator),
}

impl Calibrator {
    /// Fit a calibrator of the requested method.
    pub fn fit(method: CalibrationMethod, samples: &[CalibrationSample]) -> Result<Self, CalibrationError> {
        match method {
            CalibrationMethod::Isotonic => IsotonicCalibrator::fit(samples).map(Self::Isotonic),
            CalibrationMethod::Platt => PlattCalibrator::fit(samples).map(Self::Platt),
        }
    }

    /// Return the calibration method used.
    pub fn method(&self) -> CalibrationMethod {
        match self {
            Self::Isotonic(_) => CalibrationMethod::Isotonic,
            Self::Platt(_) => CalibrationMethod::Platt,
        }
    }

    /// Calibrate a raw confidence score into `[0.0, 1.0]`.
    pub fn calibrate(&self, raw_score: f64) -> f64 {
        match self {
            Self::Isotonic(c) => c.calibrate(raw_score),
            Self::Platt(c) => c.calibrate(raw_score),
        }
    }
}

/// Policy governing per-tenant auto-post threshold derivation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThresholdPolicy {
    /// Minimum empirical precision required for auto-posting (e.g. `0.98`).
    pub precision_floor: f64,
    /// Minimum reviewed samples required before an auto-post threshold can be derived.
    pub min_samples: usize,
    /// Normal quantile `z` for the Wilson score lower bound (e.g. `1.96` for 95% confidence).
    pub confidence_z: f64,
    /// Whether the Wilson score lower bound must also clear `precision_floor`.
    pub require_ci_clear: bool,
}

impl Default for ThresholdPolicy {
    fn default() -> Self {
        Self {
            precision_floor: DEFAULT_PRECISION_FLOOR,
            min_samples: DEFAULT_MIN_SAMPLES,
            confidence_z: DEFAULT_CONFIDENCE_Z,
            require_ci_clear: true,
        }
    }
}

impl ThresholdPolicy {
    /// Construct a policy for evaluation or custom tenant rules, validating bounds.
    pub fn new(
        precision_floor: f64,
        min_samples: usize,
        confidence_z: f64,
        require_ci_clear: bool,
    ) -> Result<Self, CalibrationError> {
        if !precision_floor.is_finite() || precision_floor <= 0.0 || precision_floor > 1.0 {
            return Err(CalibrationError::InvalidPolicy(
                "precision_floor must be in (0.0, 1.0]",
            ));
        }
        if min_samples == 0 {
            return Err(CalibrationError::InvalidPolicy("min_samples must be >= 1"));
        }
        if !confidence_z.is_finite() || confidence_z < 0.0 {
            return Err(CalibrationError::InvalidPolicy(
                "confidence_z must be finite and >= 0.0",
            ));
        }
        Ok(Self {
            precision_floor,
            min_samples,
            confidence_z,
            require_ci_clear,
        })
    }
}

/// Lower bound of the Wilson score binomial confidence interval.
pub fn wilson_lower_bound(successes: usize, total: usize, z: f64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    let n = total as f64;
    let p = (successes as f64 / n).clamp(0.0, 1.0);
    let z2 = z * z;
    let denom = 1.0 + z2 / n;
    let center = p + z2 / (2.0 * n);
    let margin = z * ((p * (1.0 - p) + z2 / (4.0 * n)) / n).sqrt();
    ((center - margin) / denom).clamp(0.0, 1.0)
}

/// Why threshold derivation succeeded or failed closed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ThresholdReason {
    Derived,
    InsufficientSamples { have: usize, required: usize },
    FloorNotMet { best_precision: f64, required: f64 },
}

/// Result of deriving a per-tenant auto-post threshold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThresholdOutcome {
    pub threshold: Option<f64>,
    pub reason: ThresholdReason,
    pub precision: Option<f64>,
    pub recall: Option<f64>,
    pub auto_post_rate: Option<f64>,
    pub wilson_lower: Option<f64>,
}

/// Derive the lowest calibrated probability threshold that satisfies `policy`.
///
/// Selecting the lowest qualifying threshold maximizes recall of billable time while
/// maintaining the precision floor (and optionally the Wilson lower bound).
pub fn derive_threshold(
    calibrated_probs: &[f64],
    labels: &[bool],
    policy: &ThresholdPolicy,
) -> Result<ThresholdOutcome, CalibrationError> {
    if calibrated_probs.len() != labels.len() {
        return Err(CalibrationError::LengthMismatch {
            probs: calibrated_probs.len(),
            labels: labels.len(),
        });
    }
    if calibrated_probs.is_empty() {
        return Err(CalibrationError::EmptySamples);
    }

    let n = calibrated_probs.len();
    if n < policy.min_samples {
        return Ok(ThresholdOutcome {
            threshold: None,
            reason: ThresholdReason::InsufficientSamples {
                have: n,
                required: policy.min_samples,
            },
            precision: None,
            recall: None,
            auto_post_rate: None,
            wilson_lower: None,
        });
    }

    let total_positives = labels.iter().filter(|&&y| y).count();

    let mut candidates = calibrated_probs.to_vec();
    candidates.sort_by(f64::total_cmp);
    candidates.dedup_by(|a, b| (*a - *b).abs() <= 1e-12);

    let mut best_precision = 0.0_f64;

    for &t in &candidates {
        let mut accepted = 0_usize;
        let mut tp = 0_usize;
        for (&p, &y) in calibrated_probs.iter().zip(labels.iter()) {
            if p >= t {
                accepted += 1;
                if y {
                    tp += 1;
                }
            }
        }
        if accepted == 0 {
            continue;
        }
        let precision = tp as f64 / accepted as f64;
        if precision > best_precision {
            best_precision = precision;
        }
        let lower = wilson_lower_bound(tp, accepted, policy.confidence_z);
        let ci_ok = !policy.require_ci_clear || lower >= policy.precision_floor;

        if precision >= policy.precision_floor && ci_ok {
            let recall = if total_positives == 0 {
                1.0
            } else {
                tp as f64 / total_positives as f64
            };
            return Ok(ThresholdOutcome {
                threshold: Some(t),
                reason: ThresholdReason::Derived,
                precision: Some(precision),
                recall: Some(recall),
                auto_post_rate: Some(accepted as f64 / n as f64),
                wilson_lower: Some(lower),
            });
        }
    }

    Ok(ThresholdOutcome {
        threshold: None,
        reason: ThresholdReason::FloorNotMet {
            best_precision,
            required: policy.precision_floor,
        },
        precision: None,
        recall: None,
        auto_post_rate: None,
        wilson_lower: None,
    })
}

/// One bin in a reliability diagram.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReliabilityBin {
    pub bin_index: usize,
    pub lower: f64,
    pub upper: f64,
    pub count: usize,
    pub mean_predicted: f64,
    pub empirical_accuracy: f64,
    pub calibration_gap: f64,
}

/// Full calibration and threshold reliability summary for an evaluation report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReliabilityMetrics {
    pub sample_count: usize,
    pub bin_count: usize,
    pub bins: Vec<ReliabilityBin>,
    pub ece: f64,
    pub mce: f64,
    pub brier_score: f64,
    pub log_loss: f64,
    pub overall_accuracy: f64,
    pub precision_at_threshold: Option<f64>,
    pub recall_at_threshold: Option<f64>,
    pub auto_post_rate: Option<f64>,
    pub wilson_lower_at_threshold: Option<f64>,
}

/// Compute reliability bins, ECE, MCE, Brier score, log loss, and threshold metrics.
pub fn compute_reliability_metrics(
    calibrated_probs: &[f64],
    labels: &[bool],
    threshold: Option<f64>,
    bin_count: usize,
    confidence_z: f64,
) -> Result<ReliabilityMetrics, CalibrationError> {
    if calibrated_probs.len() != labels.len() {
        return Err(CalibrationError::LengthMismatch {
            probs: calibrated_probs.len(),
            labels: labels.len(),
        });
    }
    if calibrated_probs.is_empty() {
        return Err(CalibrationError::EmptySamples);
    }
    if bin_count == 0 {
        return Err(CalibrationError::InvalidBinCount(bin_count));
    }

    let n = calibrated_probs.len();
    let mut bin_counts = vec![0_usize; bin_count];
    let mut bin_sum_p = vec![0.0_f64; bin_count];
    let mut bin_sum_y = vec![0.0_f64; bin_count];

    let mut brier_sum = 0.0_f64;
    let mut log_loss_sum = 0.0_f64;
    let mut total_correct = 0_usize;

    for (index, (&p_raw, &y_bool)) in calibrated_probs.iter().zip(labels.iter()).enumerate() {
        if !p_raw.is_finite() || !(0.0..=1.0).contains(&p_raw) {
            return Err(CalibrationError::InvalidScore { index, score: p_raw });
        }
        let y = if y_bool { 1.0 } else { 0.0 };
        if y_bool {
            total_correct += 1;
        }
        brier_sum += (p_raw - y) * (p_raw - y);

        let p_clip = p_raw.clamp(1e-12, 1.0 - 1e-12);
        log_loss_sum -= y * p_clip.ln() + (1.0 - y) * (1.0 - p_clip).ln();

        let raw_idx = (p_raw * bin_count as f64).floor() as usize;
        let b = raw_idx.min(bin_count - 1);
        bin_counts[b] += 1;
        bin_sum_p[b] += p_raw;
        bin_sum_y[b] += y;
    }

    let mut bins = Vec::with_capacity(bin_count);
    let mut ece = 0.0_f64;
    let mut mce = 0.0_f64;

    for b in 0..bin_count {
        let lower = b as f64 / bin_count as f64;
        let upper = (b + 1) as f64 / bin_count as f64;
        let count = bin_counts[b];
        if count == 0 {
            bins.push(ReliabilityBin {
                bin_index: b,
                lower,
                upper,
                count: 0,
                mean_predicted: 0.0,
                empirical_accuracy: 0.0,
                calibration_gap: 0.0,
            });
        } else {
            let mean_predicted = bin_sum_p[b] / count as f64;
            let empirical_accuracy = bin_sum_y[b] / count as f64;
            let gap = (mean_predicted - empirical_accuracy).abs();
            ece += (count as f64 / n as f64) * gap;
            if gap > mce {
                mce = gap;
            }
            bins.push(ReliabilityBin {
                bin_index: b,
                lower,
                upper,
                count,
                mean_predicted,
                empirical_accuracy,
                calibration_gap: gap,
            });
        }
    }

    let (precision_at_threshold, recall_at_threshold, auto_post_rate, wilson_lower_at_threshold) =
        if let Some(t) = threshold {
            let mut accepted = 0_usize;
            let mut tp = 0_usize;
            for (&p, &y) in calibrated_probs.iter().zip(labels.iter()) {
                if p >= t {
                    accepted += 1;
                    if y {
                        tp += 1;
                    }
                }
            }
            if accepted == 0 {
                (Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            } else {
                let precision = tp as f64 / accepted as f64;
                let recall = if total_correct == 0 {
                    1.0
                } else {
                    tp as f64 / total_correct as f64
                };
                let rate = accepted as f64 / n as f64;
                let lower = wilson_lower_bound(tp, accepted, confidence_z);
                (Some(precision), Some(recall), Some(rate), Some(lower))
            }
        } else {
            (None, None, None, None)
        };

    Ok(ReliabilityMetrics {
        sample_count: n,
        bin_count,
        bins,
        ece,
        mce,
        brier_score: brier_sum / n as f64,
        log_loss: log_loss_sum / n as f64,
        overall_accuracy: total_correct as f64 / n as f64,
        precision_at_threshold,
        recall_at_threshold,
        auto_post_rate,
        wilson_lower_at_threshold,
    })
}

/// Format a reliability diagram as a Markdown table and summary for evaluation reports.
pub fn format_reliability_diagram(metrics: &ReliabilityMetrics) -> String {
    let mut out = String::new();
    out.push_str("| Bin | Range | Count | Mean Predicted | Empirical Accuracy | Gap |\n");
    out.push_str("|---|---|---|---|---|---|\n");
    for bin in &metrics.bins {
        out.push_str(&format!(
            "| {} | [{:.2}, {:.2}] | {} | {:.4} | {:.4} | {:.4} |\n",
            bin.bin_index,
            bin.lower,
            bin.upper,
            bin.count,
            bin.mean_predicted,
            bin.empirical_accuracy,
            bin.calibration_gap,
        ));
    }
    out.push_str(&format!(
        "\nSummary: n={}, accuracy={:.4}, ECE={:.4}, MCE={:.4}, Brier={:.4}, LogLoss={:.4}",
        metrics.sample_count,
        metrics.overall_accuracy,
        metrics.ece,
        metrics.mce,
        metrics.brier_score,
        metrics.log_loss,
    ));
    if let (Some(prec), Some(rec), Some(rate)) = (
        metrics.precision_at_threshold,
        metrics.recall_at_threshold,
        metrics.auto_post_rate,
    ) {
        out.push_str(&format!(
            ", precision@threshold={:.4}, recall@threshold={:.4}, auto_post_rate={:.4}",
            prec, rec, rate
        ));
    }
    out.push('\n');
    out
}

/// Calibration state and derived threshold for a single tenant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TenantCalibration {
    pub tenant_id: String,
    pub calibrator: Calibrator,
    pub threshold: ThresholdOutcome,
    pub reliability: ReliabilityMetrics,
}

/// Why a proposal was routed to review instead of auto-posting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewGateReason {
    UncalibratedTenant,
    NoDerivedThreshold,
    BelowThreshold,
}

/// Decision produced by the per-tenant calibration gate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum AutoPostDecision {
    AutoPost {
        calibrated_probability: f64,
        threshold: f64,
    },
    NeedsReview {
        reason: ReviewGateReason,
        calibrated_probability: Option<f64>,
        threshold: Option<f64>,
    },
}

/// Outcome of a rolling weekly precision audit sample (AUTONOMY.md).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SamplingCheck {
    Pass {
        observed_precision: f64,
        sample_count: usize,
    },
    Demote {
        observed_precision: f64,
        sample_count: usize,
        floor: f64,
    },
    InsufficientSamples {
        sample_count: usize,
        required: usize,
    },
}

/// Per-tenant calibration registry. Each tenant's curve and threshold stay isolated.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CalibrationRegistry {
    tenants: BTreeMap<String, TenantCalibration>,
}

impl CalibrationRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Fit calibration, derive threshold, and compute reliability metrics for one tenant.
    pub fn fit_tenant(
        &mut self,
        tenant_id: &str,
        samples: &[CalibrationSample],
        method: CalibrationMethod,
        policy: &ThresholdPolicy,
    ) -> Result<&TenantCalibration, CalibrationError> {
        let trimmed = tenant_id.trim();
        if trimmed.is_empty() {
            return Err(CalibrationError::EmptyTenantId);
        }

        let calibrator = Calibrator::fit(method, samples)?;
        let probs: Vec<f64> = samples.iter().map(|s| calibrator.calibrate(s.score)).collect();
        let labels: Vec<bool> = samples.iter().map(|s| s.correct).collect();
        let threshold = derive_threshold(&probs, &labels, policy)?;
        let reliability = compute_reliability_metrics(
            &probs,
            &labels,
            threshold.threshold,
            DEFAULT_BIN_COUNT,
            policy.confidence_z,
        )?;

        let record = TenantCalibration {
            tenant_id: trimmed.to_owned(),
            calibrator,
            threshold,
            reliability,
        };
        self.tenants.insert(trimmed.to_owned(), record);
        Ok(self.tenants.get(trimmed).expect("just inserted"))
    }

    /// Look up a tenant's fitted calibration record.
    pub fn get(&self, tenant_id: &str) -> Option<&TenantCalibration> {
        self.tenants.get(tenant_id.trim())
    }

    /// Evaluate a raw model score against a tenant's calibrated threshold (fails closed).
    pub fn evaluate(&self, tenant_id: &str, raw_score: f64) -> AutoPostDecision {
        let Some(record) = self.get(tenant_id) else {
            return AutoPostDecision::NeedsReview {
                reason: ReviewGateReason::UncalibratedTenant,
                calibrated_probability: None,
                threshold: None,
            };
        };
        let calibrated = record.calibrator.calibrate(raw_score);
        let Some(threshold) = record.threshold.threshold else {
            return AutoPostDecision::NeedsReview {
                reason: ReviewGateReason::NoDerivedThreshold,
                calibrated_probability: Some(calibrated),
                threshold: None,
            };
        };
        if calibrated >= threshold {
            AutoPostDecision::AutoPost {
                calibrated_probability: calibrated,
                threshold,
            }
        } else {
            AutoPostDecision::NeedsReview {
                reason: ReviewGateReason::BelowThreshold,
                calibrated_probability: Some(calibrated),
                threshold: Some(threshold),
            }
        }
    }

    /// Check a rolling audit sample of auto-posted entries against the precision floor.
    pub fn check_rolling_sample(
        samples: &[CalibrationSample],
        precision_floor: f64,
        min_samples: usize,
    ) -> Result<SamplingCheck, CalibrationError> {
        if !precision_floor.is_finite() || precision_floor <= 0.0 || precision_floor > 1.0 {
            return Err(CalibrationError::InvalidPolicy(
                "precision_floor must be in (0.0, 1.0]",
            ));
        }
        if min_samples == 0 {
            return Err(CalibrationError::InvalidPolicy("min_samples must be >= 1"));
        }
        if samples.len() < min_samples {
            return Ok(SamplingCheck::InsufficientSamples {
                sample_count: samples.len(),
                required: min_samples,
            });
        }
        validate_samples(samples)?;
        let correct = samples.iter().filter(|s| s.correct).count();
        let observed = correct as f64 / samples.len() as f64;
        if observed >= precision_floor {
            Ok(SamplingCheck::Pass {
                observed_precision: observed,
                sample_count: samples.len(),
            })
        } else {
            Ok(SamplingCheck::Demote {
                observed_precision: observed,
                sample_count: samples.len(),
                floor: precision_floor,
            })
        }
    }
}
