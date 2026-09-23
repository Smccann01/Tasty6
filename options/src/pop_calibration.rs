use crate::types::{CalibrationBucket, CalibrationCurve, SpreadEvaluation};

pub const SIM_POP_CALIBRATION_VERSION: &str = "TASTY6_SIM_POP_CALIBRATION_V1";
const EDGES: [f64; 7] = [0.0, 0.45, 0.55, 0.65, 0.75, 0.85, 1.000_000_1];
const MIN_TOTAL_SAMPLES: u64 = 8;

/// Shrinks uncalibrated modeled POP toward 0.5 so a 0.95 raw row is not treated as 0.95.
#[must_use]
pub fn shrink_raw_pop(raw: f64) -> f64 {
    if !raw.is_finite() {
        return 0.5;
    }
    (0.5 + 0.2 * (raw.clamp(0.0, 1.0) - 0.5)).clamp(0.02, 0.98)
}

/// POP used for SIM gates and ranking: calibrated when present, otherwise shrunk raw.
#[must_use]
pub fn selection_pop(evaluation: &SpreadEvaluation) -> f64 {
    evaluation.calibration.as_ref().map_or_else(
        || shrink_raw_pop(evaluation.probability_profit),
        |calibration| calibration.calibrated_probability_profit,
    )
}

/// Fits a Laplace-smoothed reliability curve from closed SIM outcomes.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn fit_sim_pop_curve(
    observations: impl IntoIterator<Item = (f64, bool)>,
) -> Option<CalibrationCurve> {
    let mut counts = [(0_u64, 0_u64); 6];
    let mut total = 0_u64;
    for (raw, win) in observations {
        if !raw.is_finite() {
            continue;
        }
        let Some(index) = pop_bin(raw) else {
            continue;
        };
        counts[index].1 = counts[index].1.saturating_add(1);
        if win {
            counts[index].0 = counts[index].0.saturating_add(1);
        }
        total = total.saturating_add(1);
    }
    if total < MIN_TOTAL_SAMPLES {
        return None;
    }
    let buckets = (0..6)
        .map(|index| {
            let (wins, n) = counts[index];
            CalibrationBucket {
                predicted_lower_inclusive: EDGES[index],
                predicted_upper_exclusive: EDGES[index + 1].min(1.0),
                observed_success: (wins as f64 + 1.0) / (n as f64 + 2.0),
                sample_size: n,
            }
        })
        .collect();
    Some(CalibrationCurve {
        calibration_version: SIM_POP_CALIBRATION_VERSION.to_owned(),
        buckets,
    })
}

fn pop_bin(raw: f64) -> Option<usize> {
    EDGES
        .windows(2)
        .position(|edges| raw >= edges[0] && raw < edges[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrink_does_not_treat_ninety_five_as_ninety_five() {
        let shrunk = shrink_raw_pop(0.95);
        assert!(shrunk < 0.70);
        assert!(shrunk > 0.50);
    }

    #[test]
    fn high_raw_pop_bucket_maps_to_low_realized_win_rate() {
        let mut observations = Vec::new();
        for _ in 0..20 {
            observations.push((0.90, false));
        }
        observations.push((0.90, true));
        let curve = fit_sim_pop_curve(observations).unwrap();
        let high = curve
            .buckets
            .iter()
            .find(|bucket| bucket.predicted_lower_inclusive >= 0.85)
            .unwrap();
        assert!(high.observed_success < 0.20);
        assert_eq!(high.sample_size, 21);
    }

    #[test]
    fn thin_history_returns_no_curve() {
        assert!(fit_sim_pop_curve([(0.7, true), (0.6, false)]).is_none());
    }

    #[test]
    fn fitted_curve_keeps_empty_low_pop_bins() {
        let observations = (0..20)
            .map(|_| (0.90, false))
            .chain(std::iter::once((0.90, true)));
        let curve = fit_sim_pop_curve(observations).unwrap();
        assert!(
            curve
                .buckets
                .iter()
                .any(|bucket| bucket.sample_size == 0 && bucket.predicted_upper_exclusive <= 0.55)
        );
        assert!(curve.buckets.iter().any(|bucket| bucket.sample_size > 0));
    }
}
