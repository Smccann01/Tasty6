//! Shadow structure identity from the served `TastyCast` forecast.
//!
//! This names a family. It cannot open expression search, prune, or authorize SIM/LIVE.

use crate::{
    BarrierSide, ForecastAcceptance, ForecastArchetype, RunDirection, RunState, TastyCastForecast,
};
use serde::{Deserialize, Serialize};

pub const STRUCTURE_ADVICE_POLICY_VERSION: &str = "TASTYCAST_STRUCTURE_ADVICE_V1";
pub const STRUCTURE_ADVICE_POLICY_VERSION_V2: &str = "TASTYCAST_STRUCTURE_ADVICE_V2";
pub const STRUCTURE_ADVICE_POLICY_VERSION_V3: &str =
    "TASTYCAST_STRUCTURE_ADVICE_V3_MAGAZINE_STAGING";
pub const STRUCTURE_ADVICE_AUTHORITY: &str = "SHADOW_STRUCTURE_ADVICE_NO_EXECUTION_AUTHORITY";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StructureKind {
    LongCall,
    LongPut,
    BullCallDebit,
    BullPutCredit,
    BearPutDebit,
    BearCallCredit,
    None,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StructureAdviceGate {
    ExpressionsOpen,
    ExpressionsClosed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructureAdviceNote {
    pub model_id: String,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructureAdviceEvidence {
    pub probability_up: f64,
    pub direction_edge: f64,
    pub upside_touch: Option<f64>,
    pub downside_touch: Option<f64>,
    pub regime: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForecastStructureAdvice {
    pub schema_version: u32,
    pub policy_version: String,
    pub authority: String,
    pub forecast_id: String,
    pub horizon_seconds: u32,
    pub archetype: ForecastArchetype,
    pub advised_kind: StructureKind,
    pub alternate_kind: Option<StructureKind>,
    pub gate: StructureAdviceGate,
    pub reason_codes: Vec<String>,
    pub served_evidence: StructureAdviceEvidence,
    pub v4_notes: Vec<StructureAdviceNote>,
}

#[must_use]
pub fn advise_structure(
    forecast: &TastyCastForecast,
    acceptance: &ForecastAcceptance,
    v4_notes: Vec<StructureAdviceNote>,
) -> ForecastStructureAdvice {
    let probability_up = forecast
        .horizon(acceptance.horizon_seconds)
        .map_or(0.5, |horizon| horizon.probability_up);
    let (upside_touch, downside_touch) = barrier_touches(forecast, acceptance.horizon_seconds);
    let mut reason_codes = acceptance.reason_codes.clone();
    if let (Some(upside), Some(downside)) = (upside_touch, downside_touch) {
        let bullish = matches!(
            acceptance.archetype,
            ForecastArchetype::StrongBullish | ForecastArchetype::ModerateBullish
        );
        let bearish = matches!(
            acceptance.archetype,
            ForecastArchetype::StrongBearish | ForecastArchetype::ModerateBearish
        );
        if (bullish && downside > upside + 0.15) || (bearish && upside > downside + 0.15) {
            reason_codes.push("FORECAST_STRIKE_MAP_DISAGREES".to_owned());
        }
    }

    let accepted = acceptance.accepted();
    let (advised_kind, alternate_kind) = if accepted {
        reason_codes.push("STRUCTURE_FROM_SERVED_ARCHETYPE".to_owned());
        reason_codes.push("STRUCTURE_DEFINED_RISK_CREDIT_FIRST".to_owned());
        match acceptance.archetype {
            ForecastArchetype::StrongBullish | ForecastArchetype::ModerateBullish => (
                StructureKind::BullPutCredit,
                Some(StructureKind::BullCallDebit),
            ),
            ForecastArchetype::StrongBearish | ForecastArchetype::ModerateBearish => (
                StructureKind::BearCallCredit,
                Some(StructureKind::BearPutDebit),
            ),
            ForecastArchetype::Neutral | ForecastArchetype::Uncertain => {
                (StructureKind::None, None)
            }
        }
    } else {
        reason_codes.push("STRUCTURE_NONE_WHILE_EXPRESSIONS_CLOSED".to_owned());
        (StructureKind::None, None)
    };

    finish_advice(
        forecast,
        acceptance,
        STRUCTURE_ADVICE_POLICY_VERSION,
        advised_kind,
        alternate_kind,
        if accepted {
            StructureAdviceGate::ExpressionsOpen
        } else {
            StructureAdviceGate::ExpressionsClosed
        },
        reason_codes,
        probability_up,
        upside_touch,
        downside_touch,
        v4_notes,
    )
}

/// Directional debit-only advice when a causal run is armed. Credits are not an alternate.
#[must_use]
pub fn advise_structure_v2(
    forecast: &TastyCastForecast,
    acceptance: &ForecastAcceptance,
    run: &RunState,
    v4_notes: Vec<StructureAdviceNote>,
) -> ForecastStructureAdvice {
    let probability_up = forecast
        .horizon(acceptance.horizon_seconds)
        .map_or(0.5, |horizon| horizon.probability_up);
    let (upside_touch, downside_touch) = barrier_touches(forecast, acceptance.horizon_seconds);
    let mut reason_codes = acceptance.reason_codes.clone();
    reason_codes.extend(run.reason_codes.iter().cloned());

    let (advised_kind, alternate_kind, gate) = match run.state {
        RunDirection::RunUp => {
            reason_codes.push("STRUCTURE_DEFINED_RISK_DIRECTIONAL_ON_RUN".to_owned());
            (
                StructureKind::BullCallDebit,
                None,
                StructureAdviceGate::ExpressionsOpen,
            )
        }
        RunDirection::RunDown => {
            reason_codes.push("STRUCTURE_DEFINED_RISK_DIRECTIONAL_ON_RUN".to_owned());
            (
                StructureKind::BearPutDebit,
                None,
                StructureAdviceGate::ExpressionsOpen,
            )
        }
        RunDirection::None => {
            reason_codes.push("STRUCTURE_NONE_WHILE_RUN_NOT_ARMED".to_owned());
            (
                StructureKind::None,
                None,
                StructureAdviceGate::ExpressionsClosed,
            )
        }
    };

    finish_advice(
        forecast,
        acceptance,
        STRUCTURE_ADVICE_POLICY_VERSION_V2,
        advised_kind,
        alternate_kind,
        gate,
        reason_codes,
        probability_up,
        upside_touch,
        downside_touch,
        v4_notes,
    )
}

/// Names a direction-aligned family for prebuilt magazine staging whenever the served forecast is
/// accepted. Legacy Run evidence remains visible as confirmation context but cannot delay trade
/// construction; execution still requires `consider()` and the independent fire/risk gates.
#[must_use]
pub fn advise_structure_v3(
    forecast: &TastyCastForecast,
    acceptance: &ForecastAcceptance,
    run: &RunState,
    v4_notes: Vec<StructureAdviceNote>,
) -> ForecastStructureAdvice {
    let probability_up = forecast
        .horizon(acceptance.horizon_seconds)
        .map_or(0.5, |horizon| horizon.probability_up);
    let (upside_touch, downside_touch) = barrier_touches(forecast, acceptance.horizon_seconds);
    let mut reason_codes = acceptance.reason_codes.clone();
    reason_codes.extend(run.reason_codes.iter().cloned());
    let (advised_kind, alternate_kind, gate) = if acceptance.accepted() {
        reason_codes.push("STRUCTURE_STAGED_BEFORE_IGNITION".to_owned());
        reason_codes.push("RUN_CONFIRMATION_IS_NOT_CONSTRUCTION_AUTHORITY".to_owned());
        match acceptance.archetype {
            ForecastArchetype::StrongBullish | ForecastArchetype::ModerateBullish => (
                StructureKind::BullPutCredit,
                Some(StructureKind::BullCallDebit),
                StructureAdviceGate::ExpressionsOpen,
            ),
            ForecastArchetype::StrongBearish | ForecastArchetype::ModerateBearish => (
                StructureKind::BearCallCredit,
                Some(StructureKind::BearPutDebit),
                StructureAdviceGate::ExpressionsOpen,
            ),
            ForecastArchetype::Neutral | ForecastArchetype::Uncertain => (
                StructureKind::None,
                None,
                StructureAdviceGate::ExpressionsClosed,
            ),
        }
    } else {
        reason_codes.push("STRUCTURE_NONE_WHILE_EXPRESSIONS_CLOSED".to_owned());
        (
            StructureKind::None,
            None,
            StructureAdviceGate::ExpressionsClosed,
        )
    };

    finish_advice(
        forecast,
        acceptance,
        STRUCTURE_ADVICE_POLICY_VERSION_V3,
        advised_kind,
        alternate_kind,
        gate,
        reason_codes,
        probability_up,
        upside_touch,
        downside_touch,
        v4_notes,
    )
}

#[allow(clippy::too_many_arguments)]
fn finish_advice(
    forecast: &TastyCastForecast,
    acceptance: &ForecastAcceptance,
    policy_version: &str,
    advised_kind: StructureKind,
    alternate_kind: Option<StructureKind>,
    gate: StructureAdviceGate,
    reason_codes: Vec<String>,
    probability_up: f64,
    upside_touch: Option<f64>,
    downside_touch: Option<f64>,
    v4_notes: Vec<StructureAdviceNote>,
) -> ForecastStructureAdvice {
    ForecastStructureAdvice {
        schema_version: 1,
        policy_version: policy_version.to_owned(),
        authority: STRUCTURE_ADVICE_AUTHORITY.to_owned(),
        forecast_id: forecast.forecast_id.to_string(),
        horizon_seconds: acceptance.horizon_seconds,
        archetype: acceptance.archetype,
        advised_kind,
        alternate_kind,
        gate,
        reason_codes,
        served_evidence: StructureAdviceEvidence {
            probability_up,
            direction_edge: acceptance.components.direction_edge,
            upside_touch,
            downside_touch,
            regime: serde_json::to_value(forecast.regime)
                .ok()
                .and_then(|value| value.as_str().map(str::to_owned))
                .unwrap_or_else(|| "UNKNOWN".to_owned()),
        },
        v4_notes,
    }
}

fn barrier_touches(
    forecast: &TastyCastForecast,
    horizon_seconds: u32,
) -> (Option<f64>, Option<f64>) {
    let Some(surface) = forecast.barrier_surface.as_ref() else {
        return (None, None);
    };
    (
        touch_at(
            surface.barriers.iter(),
            BarrierSide::Upside,
            horizon_seconds,
        ),
        touch_at(
            surface.barriers.iter(),
            BarrierSide::Downside,
            horizon_seconds,
        ),
    )
}

fn touch_at<'a>(
    barriers: impl Iterator<Item = &'a crate::BarrierForecast>,
    side: BarrierSide,
    horizon_seconds: u32,
) -> Option<f64> {
    barriers
        .filter(|barrier| barrier.side == side)
        .min_by(|left, right| {
            (left.normalized_distance - 1.0)
                .abs()
                .total_cmp(&(right.normalized_distance - 1.0).abs())
        })
        .and_then(|barrier| {
            barrier
                .probabilities
                .iter()
                .find(|point| point.horizon_seconds == horizon_seconds)
                .map(|point| point.probability_touch)
        })
}

#[must_use]
pub fn v4_structure_notes(center: Option<&serde_json::Value>) -> Vec<StructureAdviceNote> {
    let Some(center) = center else {
        return Vec::new();
    };
    let mut notes = Vec::new();
    if let Some(risk) = center.get("competingRisk") {
        let target = risk.get("targetFirst").and_then(serde_json::Value::as_f64);
        let stop = risk.get("stopFirst").and_then(serde_json::Value::as_f64);
        if let (Some(target), Some(stop)) = (target, stop) {
            if target >= 0.45 && target > stop {
                notes.push(StructureAdviceNote {
                    model_id: "A4".to_owned(),
                    note: "Target-first is elevated; debit is more consistent than a wide credit."
                        .to_owned(),
                });
            }
            if stop >= 0.35 {
                notes.push(StructureAdviceNote {
                    model_id: "A4".to_owned(),
                    note: "Stop-first is elevated; prefer defined risk. Research only.".to_owned(),
                });
            }
        }
    }
    if center
        .get("ivForecast")
        .and_then(|value| value.get("atmIvChange"))
        .and_then(serde_json::Value::as_f64)
        .is_some_and(|change| change > 0.0)
    {
        notes.push(StructureAdviceNote {
            model_id: "A5".to_owned(),
            note: "ATM IV-up is a research note; long vega is not authorized by A5.".to_owned(),
        });
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ForecastQuality, TastyCastConfig, assess_forecast, forecast_at};
    use chrono::{DateTime, Duration};
    use tasty6_core::SnapshotId;
    use tasty6_prediction::PriceSample;

    fn samples(count: usize, drift: f64) -> Vec<PriceSample> {
        let start = DateTime::parse_from_rfc3339("2026-09-17T14:30:00Z")
            .unwrap()
            .to_utc();
        (0..count)
            .map(|index| PriceSample {
                timestamp: start + Duration::seconds(i64::try_from(index).unwrap()),
                price: 100.0 + drift * index as f64,
                snapshot_id: SnapshotId::derived(&format!("snapshot-{index}")),
            })
            .collect()
    }

    #[test]
    fn chop_abstain_advises_none_and_keeps_expressions_closed() {
        let input = samples(80, 0.0);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "SPY",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        forecast.quality = ForecastQuality::High;
        forecast.regime_confidence = 0.9;
        let horizon = forecast
            .horizons
            .iter_mut()
            .find(|item| item.horizon_seconds == 300)
            .unwrap();
        horizon.probability_up = 0.507;
        horizon.direction_agreement = 0.9;
        let acceptance = assess_forecast(&forecast, 300).unwrap();
        let advice = advise_structure(&forecast, &acceptance, Vec::new());
        assert_eq!(advice.advised_kind, StructureKind::None);
        assert_eq!(advice.gate, StructureAdviceGate::ExpressionsClosed);
        assert_eq!(advice.authority, STRUCTURE_ADVICE_AUTHORITY);
        assert!(
            advice
                .reason_codes
                .iter()
                .any(|reason| reason == "DIRECTION_EDGE_BELOW_10_PERCENT")
        );
        assert!(advice.v4_notes.is_empty());
    }

    #[test]
    fn accepted_strong_bull_advises_credit_first() {
        let input = samples(80, 0.02);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        forecast.quality = ForecastQuality::High;
        forecast.regime_confidence = 0.9;
        forecast.source_age_ms = 0;
        let horizon = forecast
            .horizons
            .iter_mut()
            .find(|item| item.horizon_seconds == 300)
            .unwrap();
        horizon.probability_up = 0.82;
        horizon.direction_agreement = 0.95;
        let acceptance = assess_forecast(&forecast, 300).unwrap();
        let advice = advise_structure(
            &forecast,
            &acceptance,
            vec![StructureAdviceNote {
                model_id: "A4".to_owned(),
                note: "shadow".to_owned(),
            }],
        );
        assert_eq!(advice.advised_kind, StructureKind::BullPutCredit);
        assert_eq!(advice.alternate_kind, Some(StructureKind::BullCallDebit));
        assert_eq!(advice.gate, StructureAdviceGate::ExpressionsOpen);
        assert!(
            advice
                .reason_codes
                .iter()
                .any(|reason| reason == "STRUCTURE_DEFINED_RISK_CREDIT_FIRST")
        );
        assert_eq!(advice.v4_notes[0].model_id, "A4");
    }

    #[test]
    fn v2_run_up_advises_debit_only() {
        let input = samples(80, 0.02);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        forecast.quality = ForecastQuality::High;
        forecast.regime_confidence = 0.9;
        forecast.source_age_ms = 0;
        let horizon = forecast
            .horizons
            .iter_mut()
            .find(|item| item.horizon_seconds == 300)
            .unwrap();
        horizon.probability_up = 0.82;
        horizon.direction_agreement = 0.95;
        let acceptance = assess_forecast(&forecast, 300).unwrap();
        let run = crate::RunState {
            policy_version: crate::RUN_DETECTOR_POLICY_VERSION.to_owned(),
            state: crate::RunDirection::RunUp,
            reason_codes: vec!["RUN_ARMED".to_owned()],
            regime: forecast.regime,
            momentum_expected_return: Some(0.012),
            horizon_seconds: 300,
        };
        let advice = advise_structure_v2(&forecast, &acceptance, &run, Vec::new());
        assert_eq!(advice.policy_version, STRUCTURE_ADVICE_POLICY_VERSION_V2);
        assert_eq!(advice.advised_kind, StructureKind::BullCallDebit);
        assert_eq!(advice.alternate_kind, None);
        assert_eq!(advice.gate, StructureAdviceGate::ExpressionsOpen);
    }

    #[test]
    fn v2_idle_run_closes_expressions() {
        let input = samples(80, 0.02);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        forecast.quality = ForecastQuality::High;
        forecast.regime_confidence = 0.9;
        let horizon = forecast
            .horizons
            .iter_mut()
            .find(|item| item.horizon_seconds == 300)
            .unwrap();
        horizon.probability_up = 0.82;
        horizon.direction_agreement = 0.95;
        let acceptance = assess_forecast(&forecast, 300).unwrap();
        let run = crate::RunState::idle(forecast.regime, "REGIME_NOT_TREND", None);
        let advice = advise_structure_v2(&forecast, &acceptance, &run, Vec::new());
        assert_eq!(advice.advised_kind, StructureKind::None);
        assert_eq!(advice.gate, StructureAdviceGate::ExpressionsClosed);
        assert!(
            advice
                .reason_codes
                .iter()
                .any(|reason| reason == "STRUCTURE_NONE_WHILE_RUN_NOT_ARMED")
        );
    }

    #[test]
    fn v3_idle_run_stages_an_accepted_forecast_without_granting_authority() {
        let input = samples(80, 0.02);
        let mut forecast = forecast_at(
            &TastyCastConfig::default(),
            "AMD",
            &input,
            input.last().unwrap().timestamp,
        )
        .unwrap();
        forecast.quality = ForecastQuality::High;
        forecast.regime_confidence = 0.9;
        forecast.source_age_ms = 0;
        let horizon = forecast
            .horizons
            .iter_mut()
            .find(|item| item.horizon_seconds == 300)
            .unwrap();
        horizon.probability_up = 0.82;
        horizon.direction_agreement = 0.95;
        let acceptance = assess_forecast(&forecast, 300).unwrap();
        let run = crate::RunState::idle(forecast.regime, "MOMENTUM_DISAGREES", Some(-0.01));
        let advice = advise_structure_v3(&forecast, &acceptance, &run, Vec::new());
        assert_eq!(advice.policy_version, STRUCTURE_ADVICE_POLICY_VERSION_V3);
        assert_eq!(advice.advised_kind, StructureKind::BullPutCredit);
        assert_eq!(advice.alternate_kind, Some(StructureKind::BullCallDebit));
        assert_eq!(advice.gate, StructureAdviceGate::ExpressionsOpen);
        assert_eq!(advice.authority, STRUCTURE_ADVICE_AUTHORITY);
        assert!(
            advice
                .reason_codes
                .iter()
                .any(|reason| reason == "RUN_CONFIRMATION_IS_NOT_CONSTRUCTION_AUTHORITY")
        );
    }

    #[test]
    fn v4_notes_do_not_change_advised_kind_on_abstain() {
        let notes = v4_structure_notes(Some(&serde_json::json!({
            "competingRisk": { "targetFirst": 0.6, "stopFirst": 0.2, "neither": 0.2 },
            "ivForecast": { "atmIvChange": 0.12, "skewChange": 0.0 }
        })));
        assert!(notes.iter().any(|note| note.model_id == "A4"));
        assert!(notes.iter().any(|note| note.model_id == "A5"));
    }
}
