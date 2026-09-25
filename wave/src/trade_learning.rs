use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

pub const TRADE_MULTI_LEARNER_SCHEMA_VERSION: u16 = 1;
pub const TRADE_MULTI_LEARNER_VERSION: &str = "TASTY6_TRADE_MULTI_LEARNER_V1";
pub const TRADE_MULTI_LEARNER_AUTHORITY: &str = "SHADOW_ONLY_NO_EXECUTION_AUTHORITY";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TradeLearnerKind {
    Ignition,
    EntryTiming,
    Structure,
    Execution,
    Management,
    GateValue,
    Reliability,
}

impl TradeLearnerKind {
    pub const ALL: [Self; 7] = [
        Self::Ignition,
        Self::EntryTiming,
        Self::Structure,
        Self::Execution,
        Self::Management,
        Self::GateValue,
        Self::Reliability,
    ];

    const fn required_evidence(self) -> &'static [&'static str] {
        match self {
            Self::Ignition => &["triggerScore", "triggerPersistenceMs"],
            Self::EntryTiming => &["waveAgeMs", "remainingMoveBps"],
            Self::Structure => &["structure"],
            Self::Execution => &[
                "feesMicros",
                "maximumLossMicros",
                "liquidityScore",
                "fillUncertaintyMicros",
            ],
            Self::Management => &["exitTrigger", "captureRatio"],
            Self::GateValue => &["gateName", "counterfactualPnlMicros"],
            Self::Reliability => &["exitMarkAgeMs", "sourceLagMs"],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TradeLearningEpisode {
    pub episode_id: String,
    pub trade_id: String,
    pub episode_class: String,
    pub trading_date: NaiveDate,
    pub symbol: String,
    pub structure: String,
    pub opened_at: DateTime<Utc>,
    pub closed_at: DateTime<Utc>,
    pub result: String,
    pub pnl_micros: i64,
    pub maximum_loss_micros: Option<i64>,
    pub return_on_defined_risk: Option<f64>,
    pub duration_seconds: Option<i64>,
    pub entry_probability_profit: Option<f64>,
    pub exit_probability_profit: Option<f64>,
    pub exit_trigger: Option<String>,
    pub fees_micros: Option<i64>,
    pub wave_id: Option<String>,
    pub trigger_score: Option<f64>,
    pub trigger_persistence_ms: Option<i64>,
    pub wave_age_ms: Option<i64>,
    pub remaining_move_bps: Option<f64>,
    pub expected_pnl_micros: Option<f64>,
    pub expected_return_on_risk: Option<f64>,
    pub liquidity_score: Option<f64>,
    pub fill_uncertainty_micros: Option<i64>,
    pub decision_latency_ms: Option<i64>,
    pub option_mfe_micros: Option<i64>,
    pub option_mae_micros: Option<i64>,
    pub maximum_available_option_pnl_micros: Option<i64>,
    pub capture_ratio: Option<f64>,
    pub exit_mark_age_ms: Option<i64>,
    pub source_lag_ms: Option<i64>,
    pub gate_name: Option<String>,
    pub gate_allowed: Option<bool>,
    pub counterfactual_pnl_micros: Option<i64>,
    pub evidence_authority: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TradeMultiLearnerArtifact {
    pub schema_version: u16,
    pub learner_version: String,
    pub authority: String,
    pub generated_at: DateTime<Utc>,
    pub trained_through: NaiveDate,
    pub episode_count: u64,
    pub minimum_samples: u64,
    pub minimum_evidence_days: u64,
    pub learners: Vec<TradeLearnerReport>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TradeLearnerReport {
    pub learner: TradeLearnerKind,
    pub authority: String,
    pub eligible_episodes: u64,
    pub missing_evidence_episodes: u64,
    pub coverage: f64,
    pub required_evidence: Vec<String>,
    pub evidence_gaps: Vec<String>,
    pub segments: Vec<TradeLearnerSegment>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TradeLearnerSegment {
    pub segment: String,
    pub samples: u64,
    pub evidence_days: u64,
    pub wins: u64,
    pub losses: u64,
    pub breakevens: u64,
    pub win_rate: f64,
    pub mean_after_cost_pnl_micros: f64,
    pub mean_return_on_defined_risk: Option<f64>,
    pub shrunk_after_cost_edge_micros: f64,
    pub conservative_edge_lower_95_micros: Option<f64>,
    pub status: String,
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum TradeLearningError {
    #[error("trade-learning episode {0} is invalid: {1}")]
    InvalidEpisode(String, String),
    #[error("duplicate trade-learning episode id {0}")]
    DuplicateEpisode(String),
}

#[derive(Default)]
struct SegmentAccumulator {
    days: BTreeSet<NaiveDate>,
    pnls: Vec<f64>,
    returns: Vec<f64>,
    wins: u64,
    losses: u64,
    breakevens: u64,
}

/// Compiles bounded, after-cost trade evidence into seven research-only learner reports.
///
/// # Errors
///
/// Returns [`TradeLearningError`] when an episode is duplicated, malformed, non-finite, or dated
/// after the declared training cutoff.
#[allow(clippy::cast_precision_loss)]
pub fn compile_trade_learners(
    episodes: &[TradeLearningEpisode],
    trained_through: NaiveDate,
    minimum_samples: u64,
    minimum_evidence_days: u64,
) -> Result<TradeMultiLearnerArtifact, TradeLearningError> {
    let mut seen = BTreeSet::new();
    for episode in episodes {
        validate_episode(episode, trained_through)?;
        if !seen.insert(episode.episode_id.clone()) {
            return Err(TradeLearningError::DuplicateEpisode(
                episode.episode_id.clone(),
            ));
        }
    }

    let learners = TradeLearnerKind::ALL
        .into_iter()
        .map(|kind| compile_learner(kind, episodes, minimum_samples, minimum_evidence_days))
        .collect();

    Ok(TradeMultiLearnerArtifact {
        schema_version: TRADE_MULTI_LEARNER_SCHEMA_VERSION,
        learner_version: TRADE_MULTI_LEARNER_VERSION.to_owned(),
        authority: TRADE_MULTI_LEARNER_AUTHORITY.to_owned(),
        generated_at: Utc::now(),
        trained_through,
        episode_count: episodes.len() as u64,
        minimum_samples,
        minimum_evidence_days,
        learners,
    })
}

fn validate_episode(
    episode: &TradeLearningEpisode,
    trained_through: NaiveDate,
) -> Result<(), TradeLearningError> {
    let invalid = |reason: &str| {
        TradeLearningError::InvalidEpisode(episode.episode_id.clone(), reason.to_owned())
    };
    if episode.episode_id.trim().is_empty()
        || episode.trade_id.trim().is_empty()
        || episode.symbol.trim().is_empty()
        || episode.structure.trim().is_empty()
    {
        return Err(invalid("identity fields must be non-empty"));
    }
    if !matches!(
        episode.episode_class.as_str(),
        "EXECUTED_TRADE" | "REJECTED_COUNTERFACTUAL"
    ) {
        return Err(invalid("episodeClass is not recognized"));
    }
    if episode.trading_date > trained_through {
        return Err(invalid("future-dated evidence is forbidden"));
    }
    if episode.closed_at < episode.opened_at {
        return Err(invalid("closedAt precedes openedAt"));
    }
    if !matches!(episode.result.as_str(), "WIN" | "LOSS" | "BREAKEVEN") {
        return Err(invalid("result must be WIN, LOSS, or BREAKEVEN"));
    }
    let finite_values = [
        episode.return_on_defined_risk,
        episode.entry_probability_profit,
        episode.exit_probability_profit,
        episode.trigger_score,
        episode.remaining_move_bps,
        episode.expected_pnl_micros,
        episode.expected_return_on_risk,
        episode.liquidity_score,
        episode.capture_ratio,
    ];
    if finite_values
        .into_iter()
        .flatten()
        .any(|value| !value.is_finite())
    {
        return Err(invalid("numeric evidence must be finite"));
    }
    if episode.maximum_loss_micros.is_some_and(|value| value <= 0)
        || episode.fees_micros.is_some_and(|value| value < 0)
        || episode
            .fill_uncertainty_micros
            .is_some_and(|value| value < 0)
        || episode.duration_seconds.is_some_and(|value| value < 0)
        || episode
            .trigger_persistence_ms
            .is_some_and(|value| value < 0)
        || episode.wave_age_ms.is_some_and(|value| value < 0)
        || episode.decision_latency_ms.is_some_and(|value| value < 0)
        || episode.exit_mark_age_ms.is_some_and(|value| value < 0)
        || episode.source_lag_ms.is_some_and(|value| value < 0)
    {
        return Err(invalid(
            "ages, durations, latencies, and maximum loss must be positive",
        ));
    }
    if episode
        .entry_probability_profit
        .is_some_and(|value| !(0.0..=1.0).contains(&value))
        || episode
            .exit_probability_profit
            .is_some_and(|value| !(0.0..=1.0).contains(&value))
        || episode
            .liquidity_score
            .is_some_and(|value| !(0.0..=100.0).contains(&value))
    {
        return Err(invalid("probability or liquidity evidence is out of range"));
    }
    Ok(())
}

#[allow(clippy::cast_precision_loss)]
fn compile_learner(
    kind: TradeLearnerKind,
    episodes: &[TradeLearningEpisode],
    minimum_samples: u64,
    minimum_evidence_days: u64,
) -> TradeLearnerReport {
    let global_mean = mean(
        episodes
            .iter()
            .filter(|episode| episode_applies(kind, episode))
            .map(|episode| episode.pnl_micros as f64),
    );
    let mut accumulators = BTreeMap::<String, SegmentAccumulator>::new();
    let mut missing = 0_u64;
    let mut applicable = 0_u64;
    for episode in episodes {
        if !episode_applies(kind, episode) {
            continue;
        }
        applicable = applicable.saturating_add(1);
        let Some(segment) = learner_segment(kind, episode) else {
            missing = missing.saturating_add(1);
            continue;
        };
        let accumulator = accumulators.entry(segment).or_default();
        accumulator.days.insert(episode.trading_date);
        accumulator.pnls.push(episode.pnl_micros as f64);
        if let Some(value) = episode.return_on_defined_risk {
            accumulator.returns.push(value);
        }
        match episode.result.as_str() {
            "WIN" => accumulator.wins = accumulator.wins.saturating_add(1),
            "LOSS" => accumulator.losses = accumulator.losses.saturating_add(1),
            _ => accumulator.breakevens = accumulator.breakevens.saturating_add(1),
        }
    }
    let eligible = applicable.saturating_sub(missing);
    let mut segments = accumulators
        .into_iter()
        .map(|(segment, accumulator)| {
            finish_segment(
                segment,
                &accumulator,
                global_mean,
                minimum_samples,
                minimum_evidence_days,
            )
        })
        .collect::<Vec<_>>();
    segments.sort_by(|left, right| left.segment.cmp(&right.segment));
    let evidence_gaps = if missing == 0 {
        Vec::new()
    } else {
        vec![format!(
            "{missing} episodes lack one or more required fields: {}",
            kind.required_evidence().join(", ")
        )]
    };
    TradeLearnerReport {
        learner: kind,
        authority: TRADE_MULTI_LEARNER_AUTHORITY.to_owned(),
        eligible_episodes: eligible,
        missing_evidence_episodes: missing,
        coverage: if applicable == 0 {
            0.0
        } else {
            eligible as f64 / applicable as f64
        },
        required_evidence: kind
            .required_evidence()
            .iter()
            .map(ToString::to_string)
            .collect(),
        evidence_gaps,
        segments,
    }
}

fn episode_applies(kind: TradeLearnerKind, episode: &TradeLearningEpisode) -> bool {
    if kind == TradeLearnerKind::GateValue {
        episode.episode_class == "REJECTED_COUNTERFACTUAL"
    } else {
        episode.episode_class == "EXECUTED_TRADE"
    }
}

#[allow(clippy::cast_precision_loss)]
fn learner_segment(kind: TradeLearnerKind, episode: &TradeLearningEpisode) -> Option<String> {
    if !episode_applies(kind, episode) {
        return None;
    }
    match kind {
        TradeLearnerKind::Ignition => Some(format!(
            "SCORE_{}__PERSISTENCE_{}",
            bucket_score(episode.trigger_score?),
            bucket_ms(episode.trigger_persistence_ms?)
        )),
        TradeLearnerKind::EntryTiming => Some(format!(
            "WAVE_AGE_{}__REMAINING_{}",
            bucket_wave_age(episode.wave_age_ms?),
            bucket_remaining(episode.remaining_move_bps?)
        )),
        TradeLearnerKind::Structure => Some(episode.structure.clone()),
        TradeLearnerKind::Execution => {
            let maximum_loss = episode.maximum_loss_micros?;
            let fee_bps = episode.fees_micros? as f64 / maximum_loss as f64 * 10_000.0;
            let fill_bps = episode.fill_uncertainty_micros? as f64 / maximum_loss as f64 * 10_000.0;
            Some(format!(
                "FEE_{}__FILL_{}__LIQUIDITY_{}",
                bucket_cost_bps(fee_bps),
                bucket_cost_bps(fill_bps),
                bucket_liquidity(episode.liquidity_score?)
            ))
        }
        TradeLearnerKind::Management => Some(format!(
            "{}__CAPTURE_{}",
            episode.exit_trigger.as_deref()?,
            bucket_capture(episode.capture_ratio?)
        )),
        TradeLearnerKind::GateValue => {
            let _counterfactual_pnl = episode.counterfactual_pnl_micros?;
            Some(format!(
                "{}__{}",
                episode.gate_name.as_deref()?,
                if episode.gate_allowed? {
                    "ALLOWED"
                } else {
                    "BLOCKED"
                }
            ))
        }
        TradeLearnerKind::Reliability => Some(format!(
            "MARK_{}__SOURCE_{}",
            bucket_ms(episode.exit_mark_age_ms?),
            bucket_ms(episode.source_lag_ms?)
        )),
    }
}

#[allow(clippy::cast_precision_loss)]
fn finish_segment(
    segment: String,
    accumulator: &SegmentAccumulator,
    global_mean: f64,
    minimum_samples: u64,
    minimum_evidence_days: u64,
) -> TradeLearnerSegment {
    let samples = accumulator.pnls.len() as u64;
    let evidence_days = accumulator.days.len() as u64;
    let segment_mean = mean(accumulator.pnls.iter().copied());
    let prior_strength = 20.0;
    let shrunk = (segment_mean * samples as f64 + global_mean * prior_strength)
        / (samples as f64 + prior_strength);
    let lower = conservative_lower_95(&accumulator.pnls);
    TradeLearnerSegment {
        segment,
        samples,
        evidence_days,
        wins: accumulator.wins,
        losses: accumulator.losses,
        breakevens: accumulator.breakevens,
        win_rate: if samples == 0 {
            0.0
        } else {
            accumulator.wins as f64 / samples as f64
        },
        mean_after_cost_pnl_micros: segment_mean,
        mean_return_on_defined_risk: (!accumulator.returns.is_empty())
            .then(|| mean(accumulator.returns.iter().copied())),
        shrunk_after_cost_edge_micros: shrunk,
        conservative_edge_lower_95_micros: lower,
        status: if samples >= minimum_samples && evidence_days >= minimum_evidence_days {
            "RESEARCH_READY"
        } else {
            "INSUFFICIENT_EVIDENCE"
        }
        .to_owned(),
    }
}

#[allow(clippy::cast_precision_loss)]
fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, count) = values.fold((0.0, 0_u64), |(sum, count), value| {
        (sum + value, count.saturating_add(1))
    });
    if count == 0 { 0.0 } else { sum / count as f64 }
}

#[allow(clippy::cast_precision_loss)]
fn conservative_lower_95(values: &[f64]) -> Option<f64> {
    if values.len() < 2 {
        return None;
    }
    let average = mean(values.iter().copied());
    let variance = values
        .iter()
        .map(|value| (value - average).powi(2))
        .sum::<f64>()
        / (values.len() - 1) as f64;
    Some(average - 1.96 * (variance / values.len() as f64).sqrt())
}

fn bucket_score(value: f64) -> &'static str {
    if value < 1.0 {
        "LOW"
    } else if value < 1.5 {
        "MEDIUM"
    } else {
        "HIGH"
    }
}

fn bucket_ms(value: i64) -> &'static str {
    if value <= 1_000 {
        "LE_1S"
    } else if value <= 3_000 {
        "LE_3S"
    } else {
        "GT_3S"
    }
}

fn bucket_wave_age(value: i64) -> &'static str {
    if value <= 20_000 {
        "FIRST_20S"
    } else if value <= 60_000 {
        "20_TO_60S"
    } else {
        "GT_60S"
    }
}

fn bucket_remaining(value: f64) -> &'static str {
    if value < 10.0 {
        "LT_10BPS"
    } else if value < 30.0 {
        "10_TO_30BPS"
    } else {
        "GE_30BPS"
    }
}

fn bucket_cost_bps(value: f64) -> &'static str {
    if value < 50.0 {
        "LOW"
    } else if value < 150.0 {
        "MEDIUM"
    } else {
        "HIGH"
    }
}

fn bucket_liquidity(value: f64) -> &'static str {
    if value < 60.0 {
        "LOW"
    } else if value < 80.0 {
        "MEDIUM"
    } else {
        "HIGH"
    }
}

fn bucket_capture(value: f64) -> &'static str {
    if value < 0.25 {
        "LT_25PCT"
    } else if value < 0.75 {
        "25_TO_75PCT"
    } else {
        "GE_75PCT"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn episode(id: &str) -> TradeLearningEpisode {
        let opened_at = Utc.with_ymd_and_hms(2026, 9, 24, 14, 30, 0).unwrap();
        TradeLearningEpisode {
            episode_id: id.to_owned(),
            trade_id: id.to_owned(),
            episode_class: "EXECUTED_TRADE".to_owned(),
            trading_date: NaiveDate::from_ymd_opt(2026, 9, 24).unwrap(),
            symbol: "AMD".to_owned(),
            structure: "BULL_CALL_DEBIT".to_owned(),
            opened_at,
            closed_at: opened_at + chrono::Duration::seconds(90),
            result: "WIN".to_owned(),
            pnl_micros: 20_000_000,
            maximum_loss_micros: Some(100_000_000),
            return_on_defined_risk: Some(0.2),
            duration_seconds: Some(90),
            entry_probability_profit: Some(0.6),
            exit_probability_profit: Some(0.7),
            exit_trigger: Some("TARGET_PROFIT".to_owned()),
            fees_micros: Some(2_000_000),
            wave_id: Some("wave-1".to_owned()),
            trigger_score: Some(1.7),
            trigger_persistence_ms: Some(1_200),
            wave_age_ms: Some(12_000),
            remaining_move_bps: Some(32.0),
            expected_pnl_micros: Some(15_000_000.0),
            expected_return_on_risk: Some(0.15),
            liquidity_score: Some(90.0),
            fill_uncertainty_micros: Some(2_000_000),
            decision_latency_ms: Some(4),
            option_mfe_micros: Some(25_000_000),
            option_mae_micros: Some(-5_000_000),
            maximum_available_option_pnl_micros: Some(25_000_000),
            capture_ratio: Some(0.8),
            exit_mark_age_ms: Some(800),
            source_lag_ms: Some(120),
            gate_name: Some("POP_FLOOR".to_owned()),
            gate_allowed: Some(true),
            counterfactual_pnl_micros: Some(20_000_000),
            evidence_authority: "SIM_OBSERVED".to_owned(),
        }
    }

    #[test]
    fn compiles_seven_shadow_learners() {
        let actual = episode("one");
        let mut counterfactual = episode("counterfactual");
        counterfactual.episode_class = "REJECTED_COUNTERFACTUAL".to_owned();
        let artifact = compile_trade_learners(
            &[actual, counterfactual],
            NaiveDate::from_ymd_opt(2026, 9, 24).unwrap(),
            10,
            3,
        )
        .unwrap();
        assert_eq!(artifact.learners.len(), 7);
        assert_eq!(artifact.authority, TRADE_MULTI_LEARNER_AUTHORITY);
        assert!(
            artifact
                .learners
                .iter()
                .all(|learner| learner.authority == TRADE_MULTI_LEARNER_AUTHORITY)
        );
        assert!(
            artifact
                .learners
                .iter()
                .all(|learner| learner.segments[0].status == "INSUFFICIENT_EVIDENCE")
        );
    }

    #[test]
    fn missing_evidence_is_reported_instead_of_invented() {
        let mut sparse = episode("sparse");
        sparse.trigger_score = None;
        sparse.source_lag_ms = None;
        let artifact = compile_trade_learners(
            &[sparse],
            NaiveDate::from_ymd_opt(2026, 9, 24).unwrap(),
            1,
            1,
        )
        .unwrap();
        let ignition = artifact
            .learners
            .iter()
            .find(|learner| learner.learner == TradeLearnerKind::Ignition)
            .unwrap();
        assert_eq!(ignition.eligible_episodes, 0);
        assert_eq!(ignition.missing_evidence_episodes, 1);
        assert!(ignition.segments.is_empty());
    }

    #[test]
    fn gate_segments_do_not_leak_the_counterfactual_outcome() {
        let mut winner = episode("winner");
        winner.episode_class = "REJECTED_COUNTERFACTUAL".to_owned();
        let mut loser = episode("loser");
        loser.episode_class = "REJECTED_COUNTERFACTUAL".to_owned();
        loser.result = "LOSS".to_owned();
        loser.pnl_micros = -10_000_000;
        loser.counterfactual_pnl_micros = Some(-10_000_000);
        let artifact = compile_trade_learners(
            &[winner, loser],
            NaiveDate::from_ymd_opt(2026, 9, 24).unwrap(),
            1,
            1,
        )
        .unwrap();
        let gate = artifact
            .learners
            .iter()
            .find(|learner| learner.learner == TradeLearnerKind::GateValue)
            .unwrap();
        assert_eq!(gate.segments.len(), 1);
        assert_eq!(gate.segments[0].segment, "POP_FLOOR__ALLOWED");
        assert_eq!(gate.segments[0].wins, 1);
        assert_eq!(gate.segments[0].losses, 1);
    }

    #[test]
    fn refuses_future_and_duplicate_evidence() {
        let item = episode("same");
        assert!(matches!(
            compile_trade_learners(
                std::slice::from_ref(&item),
                NaiveDate::from_ymd_opt(2026, 9, 23).unwrap(),
                1,
                1
            ),
            Err(TradeLearningError::InvalidEpisode(_, _))
        ));
        assert_eq!(
            compile_trade_learners(
                &[item.clone(), item],
                NaiveDate::from_ymd_opt(2026, 9, 24).unwrap(),
                1,
                1
            ),
            Err(TradeLearningError::DuplicateEpisode("same".to_owned()))
        );
    }
}
