use crate::dataset::OptimizationDataset;
use crate::model::SupervisedEnsembleModel;

/// Comprehensive evaluation report for a model on held-out test data (Specification 08 Section 5)
#[derive(Debug, Clone)]
pub struct ModelEvaluationReport {
    pub model_id: String,
    pub version: String,
    pub test_samples_count: usize,
    pub rmse_speedup_pct: f64,
    pub mae_speedup_pct: f64,
    pub expected_calibration_error: f64,
    pub spearman_rank_correlation: f64,
    pub baseline_rmse_speedup_pct: f64,
    pub relative_improvement_pct: f64,
    pub passed_gate: bool,
    pub rejection_reason: Option<String>,
}

#[derive(Debug, Clone)]
pub enum PromotionGateDecision {
    Approved(ModelEvaluationReport),
    Rejected {
        reason: String,
        report: ModelEvaluationReport,
    },
}

pub struct ModelEvaluator;

impl ModelEvaluator {
    fn fractional_ranks(values: &[f64]) -> Vec<f64> {
        let mut indexed: Vec<(usize, f64)> = values.iter().copied().enumerate().collect();
        indexed.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let mut ranks = vec![0.0; values.len()];
        let mut i = 0;
        while i < indexed.len() {
            let mut j = i + 1;
            while j < indexed.len() && indexed[j].1.total_cmp(&indexed[i].1).is_eq() {
                j += 1;
            }
            // Average 1-based rank across ties [i..j)
            let avg_rank = ((i + 1) as f64 + j as f64) / 2.0;
            for &(orig_idx, _) in &indexed[i..j] {
                ranks[orig_idx] = avg_rank;
            }
            i = j;
        }
        ranks
    }

    /// Computes tie-averaged Spearman's rank correlation coefficient between two series.
    /// Returns `f64::NAN` if any input is non-finite or series lengths mismatch, and `0.0`
    /// if fewer than 2 samples exist or either rank series is constant.
    pub fn compute_spearman_correlation(predicted: &[f64], empirical: &[f64]) -> f64 {
        if predicted.len() != empirical.len()
            || predicted.iter().any(|v| !v.is_finite())
            || empirical.iter().any(|v| !v.is_finite())
        {
            return f64::NAN;
        }
        if predicted.len() < 2 {
            return 0.0;
        }

        let pred_ranks = Self::fractional_ranks(predicted);
        let emp_ranks = Self::fractional_ranks(empirical);
        let n = predicted.len() as f64;
        let mean_p = pred_ranks.iter().sum::<f64>() / n;
        let mean_e = emp_ranks.iter().sum::<f64>() / n;

        let mut cov = 0.0;
        let mut var_p = 0.0;
        let mut var_e = 0.0;
        for i in 0..predicted.len() {
            let dp = pred_ranks[i] - mean_p;
            let de = emp_ranks[i] - mean_e;
            cov += dp * de;
            var_p += dp * dp;
            var_e += de * de;
        }
        let denom = (var_p * var_e).sqrt();
        if denom == 0.0 || !denom.is_finite() {
            0.0
        } else {
            (cov / denom).clamp(-1.0, 1.0)
        }
    }

    /// Evaluates a candidate model against held-out test data and compares with baseline
    pub fn evaluate(
        candidate: &SupervisedEnsembleModel,
        baseline: &SupervisedEnsembleModel,
        test_dataset: &OptimizationDataset,
    ) -> ModelEvaluationReport {
        const MIN_HELD_OUT_SAMPLES: usize = 2;
        let valid_records: Vec<_> = test_dataset
            .records
            .iter()
            .filter(|r| r.validate().is_ok() && r.correctness_passed)
            .collect();

        if valid_records.len() < MIN_HELD_OUT_SAMPLES {
            return ModelEvaluationReport {
                model_id: candidate.model_id.clone(),
                version: candidate.version.clone(),
                test_samples_count: valid_records.len(),
                rmse_speedup_pct: 0.0,
                mae_speedup_pct: 0.0,
                expected_calibration_error: 0.0,
                spearman_rank_correlation: 0.0,
                baseline_rmse_speedup_pct: 0.0,
                relative_improvement_pct: 0.0,
                passed_gate: false,
                rejection_reason: Some(format!(
                    "Held-out test dataset requires at least {MIN_HELD_OUT_SAMPLES} validated samples (found {})",
                    valid_records.len()
                )),
            };
        }

        let mut cand_errors_sq = 0.0;
        let mut cand_errors_abs = 0.0;
        let mut base_errors_sq = 0.0;
        let mut pred_series = Vec::new();
        let mut emp_series = Vec::new();
        let mut calibration_diffs = Vec::new();

        for rec in &valid_records {
            let feat = SupervisedEnsembleModel::to_feature_vec(&rec.features);
            let (cand_pred, _) = candidate.raw_predict(&feat);
            let (base_pred, _) = baseline.raw_predict(&feat);

            let emp_speedup_pct = (rec.speedup_factor - 1.0) * 100.0;

            let cand_err = cand_pred - emp_speedup_pct;
            let base_err = base_pred - emp_speedup_pct;

            cand_errors_sq += cand_err * cand_err;
            cand_errors_abs += cand_err.abs();
            base_errors_sq += base_err * base_err;

            pred_series.push(cand_pred);
            emp_series.push(emp_speedup_pct);

            // Statistical interval calibration (Kuleshov et al.)
            let (_, std_dev) = candidate.raw_predict(&feat);
            let margin = (1.96 * std_dev).max(8.0);
            let confidence: f64 =
                (1.0 / (1.0 + (std_dev / (cand_pred.abs() + 2.0)))).clamp(0.65, 0.95);
            let covered = if (emp_speedup_pct - cand_pred).abs() <= margin {
                1.0
            } else {
                0.0
            };
            calibration_diffs.push((confidence - covered).abs());
        }

        let n = valid_records.len() as f64;
        let rmse = (cand_errors_sq / n).sqrt();
        let mae = cand_errors_abs / n;
        let base_rmse = (base_errors_sq / n).sqrt();

        let ece = if !calibration_diffs.is_empty() {
            calibration_diffs.iter().sum::<f64>() / calibration_diffs.len() as f64
        } else {
            0.05
        };

        let spearman = Self::compute_spearman_correlation(&pred_series, &emp_series);
        let relative_improvement = if base_rmse > 0.0 {
            ((base_rmse - rmse) / base_rmse) * 100.0
        } else {
            0.0
        };

        // Specification 08 Section 5 Gate: Must not regress compared to baseline on held-out test data
        // Fail closed on any non-finite (NaN / Inf) evaluation metric.
        let mut passed_gate = true;
        let mut rejection_reason = None;

        if !rmse.is_finite()
            || !mae.is_finite()
            || !base_rmse.is_finite()
            || !spearman.is_finite()
            || !ece.is_finite()
            || !relative_improvement.is_finite()
        {
            passed_gate = false;
            rejection_reason = Some(
                "Non-finite evaluation metric (NaN/Inf) detected: failing promotion gate closed"
                    .to_string(),
            );
        } else if rmse > base_rmse {
            passed_gate = false;
            rejection_reason = Some(format!(
                "Regression detected: Candidate RMSE ({rmse:.2}) exceeds baseline RMSE ({base_rmse:.2})"
            ));
        } else if spearman < 0.0 {
            passed_gate = false;
            rejection_reason = Some(format!(
                "Negative rank correlation ({spearman:.2}): Candidate inverts strategy ranking"
            ));
        } else if ece > 0.55 {
            passed_gate = false;
            rejection_reason = Some(format!(
                "Poor calibration error ({ece:.3}): Model confidence is uncalibrated"
            ));
        }

        ModelEvaluationReport {
            model_id: candidate.model_id.clone(),
            version: candidate.version.clone(),
            test_samples_count: valid_records.len(),
            rmse_speedup_pct: rmse,
            mae_speedup_pct: mae,
            expected_calibration_error: ece,
            spearman_rank_correlation: spearman,
            baseline_rmse_speedup_pct: base_rmse,
            relative_improvement_pct: relative_improvement,
            passed_gate,
            rejection_reason,
        }
    }

    /// Evaluates for production promotion
    pub fn evaluate_for_promotion(
        candidate: &SupervisedEnsembleModel,
        baseline: &SupervisedEnsembleModel,
        test_dataset: &OptimizationDataset,
    ) -> PromotionGateDecision {
        let report = Self::evaluate(candidate, baseline, test_dataset);
        if report.passed_gate {
            PromotionGateDecision::Approved(report)
        } else {
            let reason = report
                .rejection_reason
                .clone()
                .unwrap_or_else(|| "Failed gate criteria".to_string());
            PromotionGateDecision::Rejected { reason, report }
        }
    }
}
