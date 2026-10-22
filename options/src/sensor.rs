//! Market sensor v2 and defined-risk strategy selector.
//!
//! Five readings (direction, vol level, vol trend, event, tradability) feed a table that
//! returns playbook template ids. Undefined-risk families (jade lizard, short strangle,
//! naked shorts) are mapped to the defined-risk alternate or `NO_TRADE`.

use crate::{STRATEGY_PLAYBOOK, SpreadKind};
use serde::{Deserialize, Serialize};

pub const SENSOR_VERSION: &str = "TASTY6_MARKET_SENSOR_V2";
pub const SELECTOR_VERSION: &str = "TASTY6_STRATEGY_SELECTOR_V2_DEFINED_RISK";
pub const SENSOR_CACHE_TTL_SECS: i64 = 240;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvidenceTag {
    Real,
    Proxy,
    #[default]
    Missing,
}

impl EvidenceTag {
    #[must_use]
    pub const fn as_label(self) -> &'static str {
        match self {
            Self::Real => "REAL",
            Self::Proxy => "PROXY",
            Self::Missing => "MISSING",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorEvidence {
    pub iv_rank: EvidenceTag,
    pub iv_minus_hv: EvidenceTag,
    pub liquidity: EvidenceTag,
    pub earnings: EvidenceTag,
    #[serde(rename = "macro")]
    pub macro_event: EvidenceTag,
    pub daily_trend: EvidenceTag,
    pub momentum_atr: EvidenceTag,
    pub index_context: EvidenceTag,
    pub vix: EvidenceTag,
    pub tradability: EvidenceTag,
}

impl SensorEvidence {
    #[must_use]
    pub const fn assumed_real() -> Self {
        Self {
            iv_rank: EvidenceTag::Real,
            iv_minus_hv: EvidenceTag::Real,
            liquidity: EvidenceTag::Real,
            earnings: EvidenceTag::Real,
            macro_event: EvidenceTag::Real,
            daily_trend: EvidenceTag::Real,
            momentum_atr: EvidenceTag::Real,
            index_context: EvidenceTag::Real,
            vix: EvidenceTag::Real,
            tradability: EvidenceTag::Real,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SensorDirection {
    StrongUp,
    Up,
    Neutral,
    Down,
    StrongDown,
    Unclear,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SensorVolLevel {
    High,
    Elevated,
    Low,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SensorVolTrend {
    Rich,
    Cheap,
    Expanding,
    Steady,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SensorEvent {
    None,
    Earnings,
    Macro,
    ExDividend,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
#[serde(rename_all = "camelCase", default)]
pub struct SensorInputs {
    pub probability_up: Option<f64>,
    pub forecast_quality_low: bool,
    pub regime: Option<String>,
    pub iv_rank: Option<f64>,
    pub iv_acceleration_z: Option<f64>,
    pub iv_minus_hv: Option<f64>,
    pub daily_trend_score: Option<f64>,
    pub momentum_atr: Option<f64>,
    pub context_score: Option<f64>,
    pub vix: Option<f64>,
    pub liquidity_rating: Option<f64>,
    pub quote_width_frac: Option<f64>,
    pub earnings_inside_window: bool,
    pub macro_inside_window: bool,
    pub two_expiries: bool,
    #[serde(default)]
    pub evidence: SensorEvidence,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorHysteresis {
    pub direction: SensorDirection,
    pub score: f64,
    pub frames: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorReading {
    pub version: String,
    pub direction: SensorDirection,
    pub direction_score: f64,
    pub vol_level: SensorVolLevel,
    pub vol_trend: SensorVolTrend,
    pub event: SensorEvent,
    pub tradable: bool,
    pub shock: bool,
    pub size_mult: f64,
    pub reasons: Vec<String>,
    pub evidence: SensorEvidence,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectorChoice {
    pub version: String,
    pub no_trade: bool,
    pub primary_template_id: Option<String>,
    pub alternate_template_id: Option<String>,
    pub engine_kinds: Vec<SpreadKind>,
    pub reasons: Vec<String>,
}

#[must_use]
pub fn observe_sensor(
    inputs: &SensorInputs,
    prior: Option<&SensorHysteresis>,
) -> (SensorReading, SensorHysteresis) {
    let (raw_score, mut reasons) = direction_score(inputs);
    let raw_direction = direction_from_score(raw_score, inputs);
    let (direction, frames) = apply_hysteresis(raw_direction, raw_score, prior);
    let vol_level = vol_level(inputs);
    if vol_level != raw_vol_level(inputs) {
        reasons.push("FAIL_CLOSED_IV_RANK_NOT_REAL".to_owned());
    }
    let vol_trend = vol_trend(inputs);
    let event = if inputs.earnings_inside_window {
        SensorEvent::Earnings
    } else if inputs.macro_inside_window {
        SensorEvent::Macro
    } else {
        SensorEvent::None
    };
    let shock = inputs.vix.is_some_and(|vix| vix >= 40.0)
        || inputs
            .regime
            .as_deref()
            .is_some_and(|regime| regime.eq_ignore_ascii_case("EVENT_SHOCK"));
    if shock {
        reasons.push("SHOCK".to_owned());
    }
    let tradable = tradability_ok(inputs);
    if !tradable {
        if inputs.evidence.tradability == EvidenceTag::Missing {
            reasons.push("FAIL_CLOSED_TRADABILITY_MISSING".to_owned());
        } else {
            reasons.push("TRADABILITY_FAIL".to_owned());
        }
    }
    let size_mult = if inputs.vix.is_some_and(|vix| vix >= 30.0) {
        0.5
    } else {
        1.0
    };
    reasons.push(format!("DIRECTION_{direction:?}"));
    reasons.push(format!("VOL_{vol_level:?}"));
    reasons.push(format!("TREND_{vol_trend:?}"));
    let reading = SensorReading {
        version: SENSOR_VERSION.to_owned(),
        direction,
        direction_score: raw_score,
        vol_level,
        vol_trend,
        event,
        tradable,
        shock,
        size_mult,
        reasons,
        evidence: inputs.evidence,
    };
    let memory = SensorHysteresis {
        direction,
        score: if direction == raw_direction {
            raw_score
        } else {
            prior.map_or(raw_score, |item| item.score)
        },
        frames,
    };
    (reading, memory)
}

#[must_use]
pub fn select_strategy(reading: &SensorReading, two_expiries: bool) -> SelectorChoice {
    let mut reasons = reading.reasons.clone();
    if reading.shock || !reading.tradable || reading.direction == SensorDirection::Unclear {
        reasons.push("NO_TRADE".to_owned());
        return SelectorChoice {
            version: SELECTOR_VERSION.to_owned(),
            no_trade: true,
            primary_template_id: None,
            alternate_template_id: None,
            engine_kinds: Vec::new(),
            reasons,
        };
    }
    if reading.event == SensorEvent::Macro {
        reasons.push("MACRO_STAND_ASIDE".to_owned());
        return SelectorChoice {
            version: SELECTOR_VERSION.to_owned(),
            no_trade: true,
            primary_template_id: None,
            alternate_template_id: None,
            engine_kinds: Vec::new(),
            reasons,
        };
    }
    if reading.event == SensorEvent::Earnings {
        reasons.push("EARNINGS_WINDOW_SKIP".to_owned());
        return SelectorChoice {
            version: SELECTOR_VERSION.to_owned(),
            no_trade: true,
            primary_template_id: None,
            alternate_template_id: None,
            engine_kinds: Vec::new(),
            reasons,
        };
    }
    let expanding_blocks_credit = reading.vol_trend == SensorVolTrend::Expanding;
    let (primary, alternate) = selector_cell(reading.direction, reading.vol_level, two_expiries);
    let debit_only = expanding_blocks_credit;
    if debit_only {
        reasons.push("IV_EXPANDING_DEBIT_ONLY".to_owned());
    }
    let primary = filter_expanding(primary, debit_only);
    let alternate = filter_expanding(alternate, debit_only);
    let Some(primary_id) = primary else {
        reasons.push("NO_TRADE".to_owned());
        return SelectorChoice {
            version: SELECTOR_VERSION.to_owned(),
            no_trade: true,
            primary_template_id: None,
            alternate_template_id: None,
            engine_kinds: Vec::new(),
            reasons,
        };
    };
    let engine_kinds = kinds_for(primary_id)
        .into_iter()
        .chain(alternate.into_iter().flat_map(kinds_for))
        .fold(Vec::new(), |mut acc, kind| {
            if !acc.contains(&kind) {
                acc.push(kind);
            }
            acc
        });
    reasons.push(format!("SELECT_{primary_id}"));
    SelectorChoice {
        version: SELECTOR_VERSION.to_owned(),
        no_trade: engine_kinds.is_empty(),
        primary_template_id: Some(primary_id.to_owned()),
        alternate_template_id: alternate.map(str::to_owned),
        engine_kinds,
        reasons,
    }
}

fn filter_expanding(template_id: Option<&'static str>, debit_only: bool) -> Option<&'static str> {
    let id = template_id?;
    if debit_only && is_credit_template(id) {
        None
    } else {
        Some(id)
    }
}

fn is_credit_template(id: &str) -> bool {
    id.contains("PUT_CREDIT")
        || id.contains("CALL_CREDIT")
        || id.contains("IRON_CONDOR")
        || id.contains("IRON_BUTTERFLY")
        || id.contains("ZERO_DTE")
}

fn kinds_for(template_id: &str) -> Vec<SpreadKind> {
    STRATEGY_PLAYBOOK
        .template(template_id)
        .map(|template| {
            template
                .engine_kinds
                .iter()
                .filter_map(|label| SpreadKind::from_label(label))
                .collect()
        })
        .unwrap_or_default()
}

fn selector_cell(
    direction: SensorDirection,
    vol: SensorVolLevel,
    two_expiries: bool,
) -> (Option<&'static str>, Option<&'static str>) {
    match (direction, vol) {
        (SensorDirection::StrongUp, SensorVolLevel::High | SensorVolLevel::Elevated) => (
            Some("BULL_PUT_CREDIT_INTRADAY"),
            Some("BULL_CALL_DEBIT_INTRADAY"),
        ),
        (SensorDirection::StrongUp, SensorVolLevel::Low) => {
            (Some("BULL_CALL_DEBIT_INTRADAY"), None)
        }
        (SensorDirection::Up, SensorVolLevel::High | SensorVolLevel::Elevated) => {
            (Some("BULL_PUT_CREDIT_INTRADAY"), None)
        }
        (SensorDirection::Up, SensorVolLevel::Low) => (Some("BULL_CALL_DEBIT_INTRADAY"), None),
        (SensorDirection::Neutral, SensorVolLevel::High) => (
            Some("IRON_CONDOR_INTRADAY"),
            Some("IRON_BUTTERFLY_INTRADAY"),
        ),
        (SensorDirection::Neutral, SensorVolLevel::Elevated) => {
            (Some("IRON_CONDOR_INTRADAY"), None)
        }
        (SensorDirection::Neutral, SensorVolLevel::Low) => {
            if two_expiries {
                (Some("CALENDAR_DEBIT"), None)
            } else {
                (
                    Some("CALL_BUTTERFLY_INTRADAY"),
                    Some("PUT_BUTTERFLY_INTRADAY"),
                )
            }
        }
        (
            SensorDirection::Down | SensorDirection::StrongDown,
            SensorVolLevel::High | SensorVolLevel::Elevated,
        ) => (Some("BEAR_CALL_CREDIT_INTRADAY"), None),
        (SensorDirection::Down | SensorDirection::StrongDown, SensorVolLevel::Low) => {
            (Some("BEAR_PUT_DEBIT_INTRADAY"), None)
        }
        (SensorDirection::Unclear, _) => (None, None),
    }
}

fn direction_score(inputs: &SensorInputs) -> (f64, Vec<String>) {
    let mut weighted = 0.0;
    let mut weight = 0.0;
    let mut reasons = Vec::new();
    if let Some(daily) = inputs.daily_trend_score {
        weighted += 0.35 * daily.clamp(-100.0, 100.0);
        weight += 0.35;
        reasons.push("DAILY_TREND".to_owned());
    }
    if let Some(momentum) = inputs.momentum_atr {
        let score = (momentum * 40.0).clamp(-100.0, 100.0);
        weighted += 0.20 * score;
        weight += 0.20;
        reasons.push("MOMENTUM_ATR".to_owned());
    }
    if let Some(p_up) = inputs.probability_up {
        let mut intra = (p_up - 0.5) * 200.0;
        if inputs
            .regime
            .as_deref()
            .is_some_and(|regime| regime.eq_ignore_ascii_case("TREND_UP"))
        {
            intra += 10.0;
        }
        if inputs
            .regime
            .as_deref()
            .is_some_and(|regime| regime.eq_ignore_ascii_case("TREND_DOWN"))
        {
            intra -= 10.0;
        }
        weighted += 0.25 * intra.clamp(-100.0, 100.0);
        weight += 0.25;
        reasons.push("INTRADAY_FORECAST".to_owned());
    }
    if let Some(context) = inputs.context_score {
        weighted += 0.20 * context.clamp(-100.0, 100.0);
        weight += 0.20;
        reasons.push("INDEX_CONTEXT".to_owned());
    }
    let score = if weight > 0.0 { weighted / weight } else { 0.0 };
    (score, reasons)
}

fn direction_from_score(score: f64, inputs: &SensorInputs) -> SensorDirection {
    if inputs.forecast_quality_low {
        return SensorDirection::Unclear;
    }
    if score >= 60.0 {
        SensorDirection::StrongUp
    } else if score >= 25.0 {
        SensorDirection::Up
    } else if score <= -60.0 {
        SensorDirection::StrongDown
    } else if score <= -25.0 {
        SensorDirection::Down
    } else {
        SensorDirection::Neutral
    }
}

fn apply_hysteresis(
    raw: SensorDirection,
    score: f64,
    prior: Option<&SensorHysteresis>,
) -> (SensorDirection, u8) {
    let Some(prior) = prior else {
        return (raw, 1);
    };
    if raw == prior.direction {
        return (raw, prior.frames.saturating_add(1).min(8));
    }
    let crossed = (score - prior.score).abs() >= 5.0;
    let held = prior.frames >= 3;
    if crossed && held {
        (raw, 1)
    } else {
        (prior.direction, prior.frames.saturating_add(1).min(8))
    }
}

fn vol_level(inputs: &SensorInputs) -> SensorVolLevel {
    let raw = raw_vol_level(inputs);
    if raw == SensorVolLevel::High && inputs.evidence.iv_rank != EvidenceTag::Real {
        SensorVolLevel::Elevated
    } else {
        raw
    }
}

fn raw_vol_level(inputs: &SensorInputs) -> SensorVolLevel {
    if let Some(rank) = inputs.iv_rank {
        if rank >= 50.0 {
            SensorVolLevel::High
        } else if rank >= 30.0 {
            SensorVolLevel::Elevated
        } else {
            SensorVolLevel::Low
        }
    } else {
        match inputs.regime.as_deref() {
            Some("HIGH_VOLATILITY" | "EVENT_SHOCK") => SensorVolLevel::High,
            Some("LOW_VOLATILITY") => SensorVolLevel::Low,
            _ => SensorVolLevel::Elevated,
        }
    }
}

fn vol_trend(inputs: &SensorInputs) -> SensorVolTrend {
    if inputs.iv_acceleration_z.is_some_and(|z| z >= 0.8) {
        SensorVolTrend::Expanding
    } else if inputs.iv_minus_hv.is_some_and(|spread| spread > 0.0) {
        SensorVolTrend::Rich
    } else if inputs.iv_minus_hv.is_some_and(|spread| spread < 0.0) {
        SensorVolTrend::Cheap
    } else {
        SensorVolTrend::Steady
    }
}

fn tradability_ok(inputs: &SensorInputs) -> bool {
    if inputs.evidence.tradability == EvidenceTag::Missing {
        return false;
    }
    if inputs.liquidity_rating.is_some_and(|rating| rating < 3.0) {
        return false;
    }
    if inputs.quote_width_frac.is_some_and(|width| width > 0.10) {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> SensorInputs {
        SensorInputs {
            probability_up: Some(0.50),
            evidence: SensorEvidence::assumed_real(),
            ..SensorInputs::default()
        }
    }

    #[test]
    fn high_iv_neutral_selects_iron_condor() {
        let inputs = SensorInputs {
            probability_up: Some(0.50),
            iv_rank: Some(62.0),
            evidence: SensorEvidence::assumed_real(),
            ..SensorInputs::default()
        };
        let (reading, _) = observe_sensor(&inputs, None);
        assert_eq!(reading.direction, SensorDirection::Neutral);
        assert_eq!(reading.vol_level, SensorVolLevel::High);
        let choice = select_strategy(&reading, false);
        assert_eq!(
            choice.primary_template_id.as_deref(),
            Some("IRON_CONDOR_INTRADAY")
        );
        assert!(choice.engine_kinds.contains(&SpreadKind::IronCondor));
        assert!(!choice.no_trade);
    }

    #[test]
    fn strong_up_high_iv_selects_bull_put_credit() {
        let inputs = SensorInputs {
            probability_up: Some(0.72),
            regime: Some("TREND_UP".to_owned()),
            iv_rank: Some(55.0),
            daily_trend_score: Some(80.0),
            evidence: SensorEvidence::assumed_real(),
            ..SensorInputs::default()
        };
        let (reading, _) = observe_sensor(&inputs, None);
        assert_eq!(reading.direction, SensorDirection::StrongUp);
        let choice = select_strategy(&reading, false);
        assert_eq!(
            choice.primary_template_id.as_deref(),
            Some("BULL_PUT_CREDIT_INTRADAY")
        );
    }

    #[test]
    fn low_iv_up_selects_bull_call_debit() {
        let inputs = SensorInputs {
            probability_up: Some(0.66),
            iv_rank: Some(18.0),
            evidence: SensorEvidence::assumed_real(),
            ..SensorInputs::default()
        };
        let (reading, _) = observe_sensor(&inputs, None);
        assert_eq!(reading.vol_level, SensorVolLevel::Low);
        let choice = select_strategy(&reading, false);
        assert_eq!(
            choice.primary_template_id.as_deref(),
            Some("BULL_CALL_DEBIT_INTRADAY")
        );
    }

    #[test]
    fn shock_and_unclear_are_no_trade() {
        let shock = SensorInputs {
            probability_up: Some(0.55),
            vix: Some(42.0),
            ..base()
        };
        let (reading, _) = observe_sensor(&shock, None);
        assert!(reading.shock);
        assert!(select_strategy(&reading, false).no_trade);

        let unclear = SensorInputs {
            probability_up: Some(0.70),
            forecast_quality_low: true,
            ..base()
        };
        let (reading, _) = observe_sensor(&unclear, None);
        assert_eq!(reading.direction, SensorDirection::Unclear);
        assert!(select_strategy(&reading, false).no_trade);
    }

    #[test]
    fn expanding_iv_blocks_credit_templates() {
        let inputs = SensorInputs {
            probability_up: Some(0.50),
            iv_rank: Some(60.0),
            iv_acceleration_z: Some(1.2),
            evidence: SensorEvidence::assumed_real(),
            ..SensorInputs::default()
        };
        let (reading, _) = observe_sensor(&inputs, None);
        assert_eq!(reading.vol_trend, SensorVolTrend::Expanding);
        assert!(select_strategy(&reading, false).no_trade);
    }

    #[test]
    fn hysteresis_holds_until_three_frames() {
        let up = SensorInputs {
            probability_up: Some(0.70),
            evidence: SensorEvidence::assumed_real(),
            ..SensorInputs::default()
        };
        let (first, mem) = observe_sensor(&up, None);
        assert_eq!(first.direction, SensorDirection::Up);
        let down = SensorInputs {
            probability_up: Some(0.30),
            evidence: SensorEvidence::assumed_real(),
            ..SensorInputs::default()
        };
        let (held, mem) = observe_sensor(&down, Some(&mem));
        assert_eq!(held.direction, SensorDirection::Up);
        let (held, mem) = observe_sensor(&down, Some(&mem));
        assert_eq!(held.direction, SensorDirection::Up);
        let (flipped, _) = observe_sensor(&down, Some(&mem));
        assert_eq!(flipped.direction, SensorDirection::Down);
    }

    #[test]
    fn jade_lizard_cell_uses_defined_bull_put() {
        let inputs = SensorInputs {
            probability_up: Some(0.66),
            iv_rank: Some(70.0),
            evidence: SensorEvidence::assumed_real(),
            ..SensorInputs::default()
        };
        let (reading, _) = observe_sensor(&inputs, None);
        let choice = select_strategy(&reading, false);
        assert_eq!(
            choice.primary_template_id.as_deref(),
            Some("BULL_PUT_CREDIT_INTRADAY")
        );
    }

    #[test]
    fn proxy_iv_rank_cannot_open_high_cells() {
        let mut evidence = SensorEvidence::assumed_real();
        evidence.iv_rank = EvidenceTag::Proxy;
        let inputs = SensorInputs {
            probability_up: Some(0.50),
            iv_rank: Some(62.0),
            evidence,
            ..SensorInputs::default()
        };
        let (reading, _) = observe_sensor(&inputs, None);
        assert_eq!(reading.vol_level, SensorVolLevel::Elevated);
        assert!(
            reading
                .reasons
                .iter()
                .any(|reason| reason == "FAIL_CLOSED_IV_RANK_NOT_REAL")
        );
        let choice = select_strategy(&reading, false);
        assert_eq!(
            choice.primary_template_id.as_deref(),
            Some("IRON_CONDOR_INTRADAY")
        );
        assert!(choice.alternate_template_id.is_none());
    }

    #[test]
    fn missing_tradability_is_no_trade() {
        let inputs = SensorInputs {
            probability_up: Some(0.50),
            iv_rank: Some(62.0),
            evidence: SensorEvidence::default(),
            ..SensorInputs::default()
        };
        let (reading, _) = observe_sensor(&inputs, None);
        assert!(!reading.tradable);
        assert!(select_strategy(&reading, false).no_trade);
        assert!(
            reading
                .reasons
                .iter()
                .any(|reason| reason == "FAIL_CLOSED_TRADABILITY_MISSING")
        );
    }
}
