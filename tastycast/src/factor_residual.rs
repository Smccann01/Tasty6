//! Factor-conditioned residual: learn *why* the ensemble missed, not the last print.

use crate::{
    EnsembleMember, ForecastModel, ForecastQuality, TastyCastError, TastyCastForecast,
    is_us_equity_regular_hours, us_eastern_clock_minutes,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use tasty6_core::{PredictionId, canonical_json};

pub const FACTOR_RESIDUAL_VERSION: &str = "TASTYCAST_FACTOR_RESIDUAL_V1";
const MIN_BIN_SAMPLES: u32 = 12;
const CORRECTION_CLAMP: f64 = 0.02;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FactorSnapshot {
    pub regime: String,
    pub regular_hours: bool,
    pub own_return_sign: i8,
    pub spy_return_sign: i8,
    pub momentum_vs_mean_reversion: i8,
    pub state_space_vs_ensemble: i8,
    pub session_bucket: u8,
    pub quality: String,
}

impl FactorSnapshot {
    #[must_use]
    pub fn from_forecast(
        forecast: &TastyCastForecast,
        own_return_300: Option<f64>,
        spy_return_300: Option<f64>,
    ) -> Self {
        let horizon = forecast.horizon(300).or_else(|| forecast.horizons.first());
        let ensemble = horizon.map_or(0.0, |item| item.expected_return);
        let momentum = member_return(
            horizon.map(|item| item.members.as_slice()),
            ForecastModel::Momentum,
        );
        let mean_reversion = member_return(
            horizon.map(|item| item.members.as_slice()),
            ForecastModel::MeanReversion,
        );
        let state_space = member_return(
            horizon.map(|item| item.members.as_slice()),
            ForecastModel::StateSpace,
        );
        Self {
            regime: format!("{:?}", forecast.regime).to_ascii_uppercase(),
            regular_hours: is_us_equity_regular_hours(forecast.decision_timestamp),
            own_return_sign: sign_i8(own_return_300.unwrap_or(0.0)),
            spy_return_sign: sign_i8(spy_return_300.unwrap_or(0.0)),
            momentum_vs_mean_reversion: vote_split(momentum, mean_reversion),
            state_space_vs_ensemble: vote_split(state_space, ensemble),
            session_bucket: session_bucket(forecast.decision_timestamp),
            quality: quality_label(forecast.quality),
        }
    }

    #[must_use]
    pub fn bin_key(&self) -> String {
        format!(
            "{}|rth={}|own={}|spy={}|mommr={}|ss={}|sess={}|q={}",
            self.regime,
            u8::from(self.regular_hours),
            self.own_return_sign,
            self.spy_return_sign,
            self.momentum_vs_mean_reversion,
            self.state_space_vs_ensemble,
            self.session_bucket,
            self.quality
        )
    }

    #[must_use]
    pub fn atlas_keys(&self) -> Vec<String> {
        vec![
            format!("regime:{}", self.regime),
            format!(
                "hours:{}",
                if self.regular_hours {
                    "RTH"
                } else {
                    "AFTER_HOURS"
                }
            ),
            format!(
                "beta:own{}-spy{}",
                self.own_return_sign, self.spy_return_sign
            ),
            format!("vote:mommr{}", self.momentum_vs_mean_reversion),
            format!("vote:ss{}", self.state_space_vs_ensemble),
            format!("session:{}", self.session_bucket),
            format!("quality:{}", self.quality),
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResidualBin {
    count: u32,
    sum_residual: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdaptiveFactorResidual {
    pub version: String,
    pub minimum_bin_samples: u32,
    bins: BTreeMap<String, ResidualBin>,
}

impl AdaptiveFactorResidual {
    #[must_use]
    pub fn new() -> Self {
        Self {
            version: FACTOR_RESIDUAL_VERSION.to_owned(),
            minimum_bin_samples: MIN_BIN_SAMPLES,
            bins: BTreeMap::new(),
        }
    }

    /// Records one realized residual for a factor state known at decision time.
    pub fn observe(&mut self, snapshot: &FactorSnapshot, residual: f64) {
        if !residual.is_finite() {
            return;
        }
        let bin = self.bins.entry(snapshot.bin_key()).or_insert(ResidualBin {
            count: 0,
            sum_residual: 0.0,
        });
        bin.count = bin.count.saturating_add(1);
        bin.sum_residual += residual;
    }

    /// Mean residual in this bin, or `None` if the bin is too thin (fail closed).
    #[must_use]
    pub fn correction(&self, snapshot: &FactorSnapshot) -> Option<f64> {
        let bin = self.bins.get(&snapshot.bin_key())?;
        if bin.count < self.minimum_bin_samples {
            return None;
        }
        Some((bin.sum_residual / f64::from(bin.count)).clamp(-CORRECTION_CLAMP, CORRECTION_CLAMP))
    }
}

impl Default for AdaptiveFactorResidual {
    fn default() -> Self {
        Self::new()
    }
}

/// Nudges served expected return/P(up) when this factor state has enough history.
///
/// # Errors
/// Returns an error if the residual snapshot cannot be hashed.
pub fn apply_factor_residual(
    forecast: &mut TastyCastForecast,
    residual: &AdaptiveFactorResidual,
    snapshot: &FactorSnapshot,
) -> Result<(), TastyCastError> {
    let Some(correction) = residual.correction(snapshot) else {
        return Ok(());
    };
    for horizon in &mut forecast.horizons {
        let sigma = (horizon.return_quantiles.p75 - horizon.expected_return).max(1e-9)
            / 0.674_489_750_196_081_7;
        horizon.expected_return = (horizon.expected_return + correction).clamp(-0.08, 0.08);
        horizon.expected_price = forecast.source_price * (1.0 + horizon.expected_return);
        horizon.probability_up = sigmoid(horizon.expected_return / sigma);
    }
    let digest = hex::encode(Sha256::digest(canonical_json(residual)?));
    forecast.forecast_id = PredictionId::derived(&format!(
        "{}/{}/{}",
        forecast.forecast_id, residual.version, digest
    ));
    Ok(())
}

fn member_return(members: Option<&[EnsembleMember]>, model: ForecastModel) -> f64 {
    members
        .and_then(|items| {
            items
                .iter()
                .find(|member| member.model == model)
                .and_then(|member| member.expected_return)
        })
        .unwrap_or(0.0)
}

fn sign_i8(value: f64) -> i8 {
    if value > 1e-6 {
        1
    } else if value < -1e-6 {
        -1
    } else {
        0
    }
}

fn vote_split(left: f64, right: f64) -> i8 {
    let l = sign_i8(left);
    let r = sign_i8(right);
    if l == 0 || r == 0 || l == r { 0 } else { l }
}

fn session_bucket(timestamp: DateTime<Utc>) -> u8 {
    if !is_us_equity_regular_hours(timestamp) {
        return 4;
    }
    let minutes = us_eastern_clock_minutes(timestamp);
    if minutes < 11 * 60 {
        1
    } else if minutes < 14 * 60 {
        2
    } else {
        3
    }
}

fn quality_label(quality: ForecastQuality) -> String {
    match quality {
        ForecastQuality::High => "HIGH".to_owned(),
        ForecastQuality::Medium => "MEDIUM".to_owned(),
        ForecastQuality::Low => "LOW".to_owned(),
        ForecastQuality::Abstain => "ABSTAIN".to_owned(),
    }
}

fn sigmoid(value: f64) -> f64 {
    (1.0 / (1.0 + (-1.702 * value).exp())).clamp(0.001, 0.999)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TastyCastConfig, forecast_at};
    use tasty6_core::SnapshotId;
    use tasty6_prediction::PriceSample;

    fn samples(drift: f64) -> Vec<PriceSample> {
        let start = DateTime::parse_from_rfc3339("2026-09-17T14:30:00Z")
            .unwrap()
            .to_utc();
        (0..80)
            .map(|index| PriceSample {
                timestamp: start + chrono::Duration::seconds(i64::try_from(index).unwrap()),
                price: 100.0 + drift * f64::from(index),
                snapshot_id: SnapshotId::derived(&format!("fs-{index}")),
            })
            .collect()
    }

    #[test]
    fn session_bucket_uses_eastern_open_midday_close() {
        let open = DateTime::parse_from_rfc3339("2026-09-18T13:45:00Z")
            .unwrap()
            .to_utc();
        let midday = DateTime::parse_from_rfc3339("2026-09-18T16:30:00Z")
            .unwrap()
            .to_utc();
        let close = DateTime::parse_from_rfc3339("2026-09-18T19:00:00Z")
            .unwrap()
            .to_utc();
        let after_hours = DateTime::parse_from_rfc3339("2026-09-18T21:00:00Z")
            .unwrap()
            .to_utc();
        let winter_open = DateTime::parse_from_rfc3339("2026-01-16T15:00:00Z")
            .unwrap()
            .to_utc();
        assert_eq!(session_bucket(open), 1);
        assert_eq!(session_bucket(midday), 2);
        assert_eq!(session_bucket(close), 3);
        assert_eq!(session_bucket(after_hours), 4);
        assert_eq!(session_bucket(winter_open), 1);
    }

    #[test]
    fn unseen_factor_bin_does_not_correct() {
        let residual = AdaptiveFactorResidual::new();
        let forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &samples(0.02),
            samples(0.02).last().unwrap().timestamp,
        )
        .unwrap();
        let snapshot = FactorSnapshot::from_forecast(&forecast, Some(0.01), Some(-0.01));
        assert!(residual.correction(&snapshot).is_none());
    }

    #[test]
    fn matching_bin_learns_a_negative_correction() {
        let input = samples(0.02);
        let forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        let snapshot = FactorSnapshot::from_forecast(&forecast, Some(0.01), Some(-0.01));
        let mut residual = AdaptiveFactorResidual::new();
        residual.minimum_bin_samples = 3;
        for _ in 0..5 {
            residual.observe(&snapshot, -0.01);
        }
        let novel = FactorSnapshot {
            spy_return_sign: 1,
            ..snapshot.clone()
        };
        assert!(residual.correction(&snapshot).unwrap() < 0.0);
        assert!(residual.correction(&novel).is_none());
    }
}
