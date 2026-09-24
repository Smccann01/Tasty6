use serde::{Deserialize, Serialize};

use crate::WaveForecast;

pub const REMAINING_EXCURSION_VERSION: &str = "REMAINING_EXCURSION_CURVE_V1";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemainingExcursionPoint {
    pub age_seconds: f64,
    pub conservative_move_bps: f64,
    pub expected_remaining_seconds: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemainingExcursionCurve {
    pub points: Vec<RemainingExcursionPoint>,
    pub curve_version: String,
}

impl RemainingExcursionCurve {
    #[must_use]
    pub fn linear(total_move_bps: f64, horizon_seconds: f64) -> Self {
        let horizon = horizon_seconds.max(1.0);
        let move_bps = total_move_bps.max(0.0);
        let points = [0.0, 0.05, 0.10, 0.20, 0.40, 0.70, 1.0]
            .into_iter()
            .map(|fraction| RemainingExcursionPoint {
                age_seconds: horizon * fraction,
                conservative_move_bps: move_bps * (1.0 - fraction),
                expected_remaining_seconds: horizon * (1.0 - fraction),
            })
            .collect();
        Self {
            points,
            curve_version: REMAINING_EXCURSION_VERSION.to_owned(),
        }
    }

    #[must_use]
    pub fn from_wave_forecast(forecast: &WaveForecast) -> Self {
        let age = f64::from(forecast.wave_age_seconds);
        let remaining = f64::from(forecast.expected_remaining_seconds.max(1));
        let end = age + remaining;
        let move_bps = forecast.expected_remaining_mfe_bps.max(0.0);
        let mut points = Vec::new();
        if age > 0.0 {
            points.push(RemainingExcursionPoint {
                age_seconds: 0.0,
                conservative_move_bps: move_bps,
                expected_remaining_seconds: remaining,
            });
        }
        for fraction in [0.0, 0.20, 0.40, 0.70, 1.0] {
            points.push(RemainingExcursionPoint {
                age_seconds: (remaining * fraction).mul_add(1.0, age),
                conservative_move_bps: move_bps * (1.0 - fraction),
                expected_remaining_seconds: remaining * (1.0 - fraction),
            });
        }
        if points.len() == 1 {
            points.push(RemainingExcursionPoint {
                age_seconds: end.max(1.0),
                conservative_move_bps: 0.0,
                expected_remaining_seconds: 0.0,
            });
        }
        Self {
            points,
            curve_version: REMAINING_EXCURSION_VERSION.to_owned(),
        }
    }

    #[must_use]
    pub fn estimate(&self, age_seconds: f64) -> Option<RemainingExcursionPoint> {
        if self.points.is_empty() || !age_seconds.is_finite() || age_seconds < 0.0 {
            return None;
        }
        let first = *self.points.first()?;
        if age_seconds <= first.age_seconds {
            return Some(first);
        }
        for pair in self.points.windows(2) {
            let left = pair[0];
            let right = pair[1];
            if age_seconds <= right.age_seconds {
                let width = right.age_seconds - left.age_seconds;
                if width <= 0.0 {
                    return None;
                }
                let fraction = ((age_seconds - left.age_seconds) / width).clamp(0.0, 1.0);
                return Some(RemainingExcursionPoint {
                    age_seconds,
                    conservative_move_bps: fraction.mul_add(
                        right.conservative_move_bps - left.conservative_move_bps,
                        left.conservative_move_bps,
                    ),
                    expected_remaining_seconds: fraction.mul_add(
                        right.expected_remaining_seconds - left.expected_remaining_seconds,
                        left.expected_remaining_seconds,
                    ),
                });
            }
        }
        self.points.last().copied()
    }

    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.curve_version == REMAINING_EXCURSION_VERSION
            && !self.points.is_empty()
            && self.points.iter().all(|point| {
                point.age_seconds.is_finite()
                    && point.age_seconds >= 0.0
                    && point.conservative_move_bps.is_finite()
                    && point.conservative_move_bps >= 0.0
                    && point.expected_remaining_seconds.is_finite()
                    && point.expected_remaining_seconds >= 0.0
            })
            && self.points.windows(2).all(|pair| {
                pair[0].age_seconds < pair[1].age_seconds
                    && pair[0].conservative_move_bps >= pair[1].conservative_move_bps
                    && pair[0].expected_remaining_seconds >= pair[1].expected_remaining_seconds
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolation_is_monotonic_and_bounded() {
        let curve = RemainingExcursionCurve::linear(40.0, 100.0);
        assert!(curve.is_valid());
        let estimate = curve.estimate(10.0).unwrap();
        assert!((estimate.conservative_move_bps - 36.0).abs() < 0.001);
        assert!((estimate.expected_remaining_seconds - 90.0).abs() < 0.001);
        assert!(curve.estimate(200.0).unwrap().conservative_move_bps.abs() < f64::EPSILON);
    }
}
