//! Causal 300s run detector. Composes served regime + momentum; does not add a mixture member.

use crate::{
    EnsembleMember, ForecastAcceptance, ForecastArchetype, ForecastModel, HorizonForecast,
    MarketRegime, ModelStatus, TastyCastForecast, is_us_equity_regular_hours,
};
use serde::{Deserialize, Serialize};

pub const RUN_DETECTOR_POLICY_VERSION: &str = "TASTY6_RUN_DETECTOR_V1";
pub const RUN_HORIZON_SECONDS: u32 = 300;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RunDirection {
    RunUp,
    RunDown,
    #[default]
    None,
}

impl RunDirection {
    #[must_use]
    pub const fn armed(self) -> bool {
        matches!(self, Self::RunUp | Self::RunDown)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunState {
    pub policy_version: String,
    pub state: RunDirection,
    pub reason_codes: Vec<String>,
    pub regime: MarketRegime,
    pub momentum_expected_return: Option<f64>,
    pub horizon_seconds: u32,
}

impl RunState {
    #[must_use]
    pub fn idle(regime: MarketRegime, reason: &str, momentum: Option<f64>) -> Self {
        Self {
            policy_version: RUN_DETECTOR_POLICY_VERSION.to_owned(),
            state: RunDirection::None,
            reason_codes: vec![reason.to_owned()],
            regime,
            momentum_expected_return: momentum,
            horizon_seconds: RUN_HORIZON_SECONDS,
        }
    }
}

#[must_use]
pub fn detect_run(forecast: &TastyCastForecast, acceptance: &ForecastAcceptance) -> RunState {
    let horizon = forecast.horizon(RUN_HORIZON_SECONDS);
    let momentum = horizon.and_then(momentum_member);
    let momentum_return = momentum.and_then(|member| member.expected_return);

    if forecast.quality_reason == "AFTER_HOURS_CHOP"
        || (!is_us_equity_regular_hours(forecast.decision_timestamp)
            && forecast.regime == MarketRegime::Chop)
    {
        return RunState::idle(forecast.regime, "AFTER_HOURS_CHOP", momentum_return);
    }
    if !acceptance.accepted() {
        return RunState::idle(forecast.regime, "FORECAST_NOT_ACCEPTED", momentum_return);
    }
    let Some(horizon) = horizon else {
        return RunState::idle(forecast.regime, "MOMENTUM_UNAVAILABLE", None);
    };
    let Some(momentum) = momentum else {
        return RunState::idle(forecast.regime, "MOMENTUM_UNAVAILABLE", None);
    };
    if momentum.status != ModelStatus::Active {
        return RunState::idle(
            forecast.regime,
            "MOMENTUM_UNAVAILABLE",
            momentum.expected_return,
        );
    }
    let Some(momentum_return) = momentum.expected_return else {
        return RunState::idle(forecast.regime, "MOMENTUM_UNAVAILABLE", None);
    };
    let epsilon = vote_epsilon(momentum);
    let momentum_up = momentum_return > epsilon;
    let momentum_down = momentum_return < -epsilon;
    if !momentum_up && !momentum_down {
        return RunState::idle(forecast.regime, "MOMENTUM_DISAGREES", Some(momentum_return));
    }

    let ensemble_up = horizon.probability_up >= 0.5;
    let bullish = matches!(
        acceptance.archetype,
        ForecastArchetype::StrongBullish | ForecastArchetype::ModerateBullish
    );
    let bearish = matches!(
        acceptance.archetype,
        ForecastArchetype::StrongBearish | ForecastArchetype::ModerateBearish
    );

    if bullish && ensemble_up && momentum_up {
        let mut reasons = vec![
            "RUN_ARMED".to_owned(),
            "STRUCTURE_DEFINED_RISK_DIRECTIONAL_ON_RUN".to_owned(),
        ];
        if forecast.regime == MarketRegime::TrendUp {
            reasons.push("REGIME_TREND_UP".to_owned());
        }
        return armed(
            RunDirection::RunUp,
            forecast.regime,
            Some(momentum_return),
            reasons,
        );
    }
    if bearish && !ensemble_up && momentum_down {
        let mut reasons = vec![
            "RUN_ARMED".to_owned(),
            "STRUCTURE_DEFINED_RISK_DIRECTIONAL_ON_RUN".to_owned(),
        ];
        if forecast.regime == MarketRegime::TrendDown {
            reasons.push("REGIME_TREND_DOWN".to_owned());
        }
        return armed(
            RunDirection::RunDown,
            forecast.regime,
            Some(momentum_return),
            reasons,
        );
    }
    if (bullish && ensemble_up && !momentum_up) || (bearish && !ensemble_up && !momentum_down) {
        return RunState::idle(forecast.regime, "MOMENTUM_DISAGREES", Some(momentum_return));
    }
    RunState::idle(forecast.regime, "REGIME_NOT_TREND", Some(momentum_return))
}

fn armed(
    state: RunDirection,
    regime: MarketRegime,
    momentum: Option<f64>,
    reason_codes: Vec<String>,
) -> RunState {
    RunState {
        policy_version: RUN_DETECTOR_POLICY_VERSION.to_owned(),
        state,
        reason_codes,
        regime,
        momentum_expected_return: momentum,
        horizon_seconds: RUN_HORIZON_SECONDS,
    }
}

fn momentum_member(horizon: &HorizonForecast) -> Option<&EnsembleMember> {
    horizon
        .members
        .iter()
        .find(|member| member.model == ForecastModel::Momentum)
}

fn vote_epsilon(member: &EnsembleMember) -> f64 {
    (0.20 * member.return_sigma.unwrap_or(0.0)).max(1e-6)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ForecastQuality, TastyCastConfig, assess_forecast, forecast_at};
    use chrono::{DateTime, Duration, TimeZone, Utc};
    use tasty6_core::SnapshotId;
    use tasty6_prediction::PriceSample;

    fn samples_at(start: DateTime<Utc>, count: usize, drift: f64) -> Vec<PriceSample> {
        (0..count)
            .map(|index| PriceSample {
                timestamp: start + Duration::seconds(i64::try_from(index).unwrap()),
                price: 100.0 + drift * index as f64,
                snapshot_id: SnapshotId::derived(&format!("snapshot-{index}")),
            })
            .collect()
    }

    fn rth_samples(drift: f64) -> Vec<PriceSample> {
        samples_at(
            DateTime::parse_from_rfc3339("2026-09-17T14:30:00Z")
                .unwrap()
                .to_utc(),
            80,
            drift,
        )
    }

    fn accepted_bull_forecast(drift: f64) -> (TastyCastForecast, ForecastAcceptance) {
        let input = rth_samples(drift);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        forecast.quality = ForecastQuality::High;
        forecast.quality_reason = "STRONG_CAUSAL_MODEL_AGREEMENT".to_owned();
        forecast.regime = MarketRegime::TrendUp;
        forecast.regime_confidence = 0.9;
        forecast.source_age_ms = 0;
        let horizon = forecast
            .horizons
            .iter_mut()
            .find(|item| item.horizon_seconds == 300)
            .unwrap();
        horizon.probability_up = 0.82;
        horizon.direction_agreement = 0.95;
        if let Some(member) = horizon
            .members
            .iter_mut()
            .find(|item| item.model == ForecastModel::Momentum)
        {
            member.status = ModelStatus::Active;
            member.expected_return = Some(0.012);
            member.return_sigma = Some(0.004);
        }
        let acceptance = assess_forecast(&forecast, 300).unwrap();
        (forecast, acceptance)
    }

    #[test]
    fn trend_up_accepted_bullish_momentum_up_is_run_up() {
        let (forecast, acceptance) = accepted_bull_forecast(0.02);
        let run = detect_run(&forecast, &acceptance);
        assert_eq!(run.state, RunDirection::RunUp);
        assert!(run.reason_codes.iter().any(|reason| reason == "RUN_ARMED"));
        assert_eq!(run.policy_version, RUN_DETECTOR_POLICY_VERSION);
    }

    #[test]
    fn accepted_bullish_momentum_down_is_none() {
        let (mut forecast, _) = accepted_bull_forecast(0.02);
        forecast.regime = MarketRegime::Chop;
        let horizon = forecast
            .horizons
            .iter_mut()
            .find(|item| item.horizon_seconds == 300)
            .unwrap();
        if let Some(member) = horizon
            .members
            .iter_mut()
            .find(|item| item.model == ForecastModel::Momentum)
        {
            member.expected_return = Some(-0.012);
        }
        let acceptance = assess_forecast(&forecast, 300).unwrap();
        let run = detect_run(&forecast, &acceptance);
        assert_eq!(run.state, RunDirection::None);
        assert!(
            run.reason_codes
                .iter()
                .any(|reason| reason == "MOMENTUM_DISAGREES")
        );
    }

    #[test]
    fn after_hours_chop_never_runs() {
        let start = Utc.with_ymd_and_hms(2026, 9, 18, 22, 0, 0).unwrap();
        let input = samples_at(start, 80, 0.0);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "SPY",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        forecast.regime = MarketRegime::Chop;
        forecast.quality = ForecastQuality::Low;
        forecast.quality_reason = "AFTER_HOURS_CHOP".to_owned();
        let acceptance = assess_forecast(&forecast, 300).unwrap();
        let run = detect_run(&forecast, &acceptance);
        assert_eq!(run.state, RunDirection::None);
        assert!(
            run.reason_codes
                .iter()
                .any(|reason| reason == "AFTER_HOURS_CHOP")
        );
    }
}
