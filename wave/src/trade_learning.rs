use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

pub const TRADE_MULTI_LEARNER_SCHEMA_VERSION: u16 = 2;
pub const TRADE_MULTI_LEARNER_VERSION: &str = "TASTY6_TRADE_MULTI_LEARNER_V2_WALK_FORWARD";
pub const TRADE_MULTI_LEARNER_AUTHORITY: &str = "SHADOW_ONLY_NO_EXECUTION_AUTHORITY";
pub const TRADE_LEARNER_ACTIVATION_SCHEMA_VERSION: u16 = 1;
pub const TRADE_LEARNER_ACTIVATION_VERSION: &str = "TASTY6_TRADE_LEARNER_ACTIVATION_V1";
pub const TRADE_LEARNER_ACTIVATION_AUTHORITY: &str = "SIM_ONLY_SAFETY_TIGHTENING";
pub const TRADE_LEARNER_ARTIFACT_MARKER_VERSION: &str = "TASTY6_TRADE_LEARNER_ARTIFACT_MARKER_V1";

const EVIDENCE_SUFFICIENT_FOR_REVIEW: &str = "EVIDENCE_SUFFICIENT_FOR_REVIEW";
const INSUFFICIENT_EVIDENCE: &str = "INSUFFICIENT_EVIDENCE";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LearnerRecommendationAction {
    BlockProfile,
    RetainGate,
    ReviewExitPolicy,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LearnerQualificationDisposition {
    AwaitingOutOfSampleEvidence,
    QualifiedForReview,
    RejectedByOutOfSampleEvidence,
    ReviewOnlyNotCausallyIdentified,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearnerQualificationPolicy {
    pub policy_version: String,
    pub minimum_training_samples: u64,
    pub minimum_training_days: u64,
    pub minimum_out_of_sample_samples: u64,
    pub minimum_out_of_sample_days: u64,
    pub maximum_single_day_improvement_share: f64,
    pub require_positive_lower_95: bool,
}

impl Default for LearnerQualificationPolicy {
    fn default() -> Self {
        Self {
            policy_version: "TASTY6_TRADE_LEARNER_WALK_FORWARD_V1".to_owned(),
            minimum_training_samples: 30,
            minimum_training_days: 5,
            minimum_out_of_sample_samples: 30,
            minimum_out_of_sample_days: 5,
            maximum_single_day_improvement_share: 0.60,
            require_positive_lower_95: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalkForwardQualification {
    pub policy_version: String,
    pub training_cutoff: NaiveDate,
    pub out_of_sample_samples: u64,
    pub out_of_sample_days: u64,
    pub baseline_mean_after_cost_pnl_micros: Option<f64>,
    pub challenger_mean_after_cost_pnl_micros: Option<f64>,
    pub mean_improvement_micros: Option<f64>,
    pub improvement_lower_95_micros: Option<f64>,
    pub cumulative_improvement_micros: i64,
    pub maximum_single_day_improvement_share: Option<f64>,
    pub disposition: LearnerQualificationDisposition,
    pub reason_codes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearnerRecommendation {
    pub recommendation_id: String,
    pub learner: TradeLearnerKind,
    pub segment: String,
    pub action: LearnerRecommendationAction,
    pub rationale: String,
    pub activation_eligible: bool,
    pub evidence_samples: u64,
    pub evidence_days: u64,
    pub qualification: WalkForwardQualification,
    pub authority: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TradeLearnerPolicyRule {
    pub recommendation_id: String,
    pub learner: TradeLearnerKind,
    pub segment: String,
    pub action: LearnerRecommendationAction,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TradeLearnerActivation {
    pub schema_version: u16,
    pub activation_version: String,
    pub activation_id: String,
    pub source_artifact_sha256: String,
    pub trained_through: NaiveDate,
    pub effective_trading_date: NaiveDate,
    pub activated_at: DateTime<Utc>,
    pub reviewer: String,
    pub reason: String,
    pub rules: Vec<TradeLearnerPolicyRule>,
    pub execution_scope: String,
    pub authority: String,
}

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
    pub qualification_policy: LearnerQualificationPolicy,
    pub learners: Vec<TradeLearnerReport>,
    pub recommendations: Vec<LearnerRecommendation>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TradeLearnerArtifactMarker {
    pub schema_version: u16,
    pub marker_version: String,
    pub artifact_sha256: String,
    pub learner_version: String,
    pub authority: String,
    pub generated_at: DateTime<Utc>,
    pub trained_through: NaiveDate,
    pub episode_count: u64,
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
    pub conservative_edge_upper_95_micros: Option<f64>,
    pub status: String,
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum TradeLearningError {
    #[error("trade-learning episode {0} is invalid: {1}")]
    InvalidEpisode(String, String),
    #[error("duplicate trade-learning episode id {0}")]
    DuplicateEpisode(String),
    #[error("trade-learner activation is invalid: {0}")]
    InvalidActivation(String),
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
        .collect::<Vec<_>>();
    let qualification_policy = LearnerQualificationPolicy::default();
    let recommendations =
        compile_recommendations(episodes, &learners, trained_through, &qualification_policy);

    Ok(TradeMultiLearnerArtifact {
        schema_version: TRADE_MULTI_LEARNER_SCHEMA_VERSION,
        learner_version: TRADE_MULTI_LEARNER_VERSION.to_owned(),
        authority: TRADE_MULTI_LEARNER_AUTHORITY.to_owned(),
        generated_at: Utc::now(),
        trained_through,
        episode_count: episodes.len() as u64,
        minimum_samples,
        minimum_evidence_days,
        qualification_policy,
        learners,
        recommendations,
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
    let upper = conservative_upper_95(&accumulator.pnls);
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
        conservative_edge_upper_95_micros: upper,
        status: if samples >= minimum_samples && evidence_days >= minimum_evidence_days {
            EVIDENCE_SUFFICIENT_FOR_REVIEW
        } else {
            INSUFFICIENT_EVIDENCE
        }
        .to_owned(),
    }
}

fn compile_recommendations(
    episodes: &[TradeLearningEpisode],
    learners: &[TradeLearnerReport],
    trained_through: NaiveDate,
    policy: &LearnerQualificationPolicy,
) -> Vec<LearnerRecommendation> {
    let mut recommendations = learners
        .iter()
        .flat_map(|report| {
            report.segments.iter().filter_map(move |segment| {
                if segment.status != EVIDENCE_SUFFICIENT_FOR_REVIEW
                    || segment.mean_after_cost_pnl_micros >= 0.0
                    || segment.shrunk_after_cost_edge_micros >= 0.0
                    || segment
                        .conservative_edge_upper_95_micros
                        .unwrap_or(f64::INFINITY)
                        >= 0.0
                {
                    return None;
                }
                let action = match report.learner {
                    TradeLearnerKind::GateValue => LearnerRecommendationAction::RetainGate,
                    TradeLearnerKind::Management => LearnerRecommendationAction::ReviewExitPolicy,
                    _ => LearnerRecommendationAction::BlockProfile,
                };
                let activation_eligible = report.learner == TradeLearnerKind::Structure
                    && action == LearnerRecommendationAction::BlockProfile;
                let qualification = if action == LearnerRecommendationAction::ReviewExitPolicy {
                    review_only_qualification(trained_through, policy)
                } else {
                    qualify_recommendation(
                        report.learner,
                        &segment.segment,
                        action,
                        episodes,
                        trained_through,
                        policy,
                    )
                };
                let recommendation_id =
                    recommendation_id(report.learner, &segment.segment, action, trained_through);
                Some(LearnerRecommendation {
                    recommendation_id,
                    learner: report.learner,
                    segment: segment.segment.clone(),
                    action,
                    rationale: recommendation_rationale(report.learner, action, segment),
                    activation_eligible,
                    evidence_samples: segment.samples,
                    evidence_days: segment.evidence_days,
                    qualification,
                    authority: TRADE_MULTI_LEARNER_AUTHORITY.to_owned(),
                })
            })
        })
        .collect::<Vec<_>>();
    recommendations.sort_by(|left, right| left.recommendation_id.cmp(&right.recommendation_id));
    recommendations
}

fn recommendation_rationale(
    learner: TradeLearnerKind,
    action: LearnerRecommendationAction,
    segment: &TradeLearnerSegment,
) -> String {
    format!(
        "{learner:?} segment {} has negative after-cost evidence ({} samples over {} days; conservative upper 95% edge {:.0} micros). Proposed action {action:?} remains shadow until chronological qualification and human review.",
        segment.segment,
        segment.samples,
        segment.evidence_days,
        segment
            .conservative_edge_upper_95_micros
            .unwrap_or_default(),
    )
}

fn recommendation_id(
    learner: TradeLearnerKind,
    segment: &str,
    action: LearnerRecommendationAction,
    _trained_through: NaiveDate,
) -> String {
    let identity = format!("{TRADE_MULTI_LEARNER_VERSION}|{learner:?}|{segment}|{action:?}");
    hex_digest(identity.as_bytes())[..32].to_owned()
}

fn review_only_qualification(
    trained_through: NaiveDate,
    policy: &LearnerQualificationPolicy,
) -> WalkForwardQualification {
    WalkForwardQualification {
        policy_version: policy.policy_version.clone(),
        training_cutoff: trained_through,
        out_of_sample_samples: 0,
        out_of_sample_days: 0,
        baseline_mean_after_cost_pnl_micros: None,
        challenger_mean_after_cost_pnl_micros: None,
        mean_improvement_micros: None,
        improvement_lower_95_micros: None,
        cumulative_improvement_micros: 0,
        maximum_single_day_improvement_share: None,
        disposition: LearnerQualificationDisposition::ReviewOnlyNotCausallyIdentified,
        reason_codes: vec!["ALTERNATIVE_EXIT_OUTCOME_UNOBSERVED".to_owned()],
    }
}

#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
fn qualify_recommendation(
    kind: TradeLearnerKind,
    segment: &str,
    _action: LearnerRecommendationAction,
    episodes: &[TradeLearningEpisode],
    trained_through: NaiveDate,
    policy: &LearnerQualificationPolicy,
) -> WalkForwardQualification {
    let relevant = episodes
        .iter()
        .filter(|episode| {
            episode_applies(kind, episode)
                && learner_segment(kind, episode).as_deref() == Some(segment)
        })
        .collect::<Vec<_>>();
    let dates = relevant
        .iter()
        .map(|episode| episode.trading_date)
        .collect::<BTreeSet<_>>();
    let mut improvements = Vec::new();
    let mut baseline = Vec::new();
    let mut evaluated_days = BTreeSet::new();
    let mut improvements_by_day = BTreeMap::<NaiveDate, f64>::new();
    let mut cumulative_improvement_micros = 0_i64;
    for date in dates {
        let training = relevant
            .iter()
            .filter(|episode| episode.trading_date < date)
            .map(|episode| episode.pnl_micros as f64)
            .collect::<Vec<_>>();
        let training_days = relevant
            .iter()
            .filter(|episode| episode.trading_date < date)
            .map(|episode| episode.trading_date)
            .collect::<BTreeSet<_>>();
        if u64::try_from(training.len()).unwrap_or(u64::MAX) < policy.minimum_training_samples
            || u64::try_from(training_days.len()).unwrap_or(u64::MAX) < policy.minimum_training_days
            || conservative_upper_95(&training).unwrap_or(f64::INFINITY) >= 0.0
        {
            continue;
        }
        for episode in relevant
            .iter()
            .filter(|episode| episode.trading_date == date)
        {
            let value = episode.pnl_micros as f64;
            baseline.push(value);
            improvements.push(-value);
            cumulative_improvement_micros =
                cumulative_improvement_micros.saturating_add(episode.pnl_micros.saturating_neg());
            *improvements_by_day.entry(date).or_default() -= value;
            evaluated_days.insert(date);
        }
    }
    let cumulative = improvements.iter().sum::<f64>();
    let positive_total = improvements_by_day
        .values()
        .copied()
        .filter(|value| *value > 0.0)
        .sum::<f64>();
    let maximum_day_share = (positive_total > 0.0).then(|| {
        improvements_by_day
            .values()
            .copied()
            .fold(0.0_f64, f64::max)
            / positive_total
    });
    let lower = conservative_lower_95(&improvements);
    let enough_samples = u64::try_from(improvements.len()).unwrap_or(u64::MAX)
        >= policy.minimum_out_of_sample_samples;
    let enough_days = u64::try_from(evaluated_days.len()).unwrap_or(u64::MAX)
        >= policy.minimum_out_of_sample_days;
    let concentration_ok =
        maximum_day_share.is_some_and(|share| share <= policy.maximum_single_day_improvement_share);
    let lower_ok = !policy.require_positive_lower_95 || lower.is_some_and(|value| value > 0.0);
    let mut reasons = Vec::new();
    if !enough_samples {
        reasons.push("OUT_OF_SAMPLE_SAMPLES_BELOW_MINIMUM".to_owned());
    }
    if !enough_days {
        reasons.push("OUT_OF_SAMPLE_DAYS_BELOW_MINIMUM".to_owned());
    }
    if !concentration_ok {
        reasons.push("IMPROVEMENT_TOO_CONCENTRATED".to_owned());
    }
    if !lower_ok {
        reasons.push("IMPROVEMENT_LOWER_95_NOT_POSITIVE".to_owned());
    }
    if cumulative <= 0.0 {
        reasons.push("CUMULATIVE_IMPROVEMENT_NOT_POSITIVE".to_owned());
    }
    let disposition = if !enough_samples || !enough_days {
        LearnerQualificationDisposition::AwaitingOutOfSampleEvidence
    } else if concentration_ok && lower_ok && cumulative > 0.0 {
        LearnerQualificationDisposition::QualifiedForReview
    } else {
        LearnerQualificationDisposition::RejectedByOutOfSampleEvidence
    };
    WalkForwardQualification {
        policy_version: policy.policy_version.clone(),
        training_cutoff: trained_through,
        out_of_sample_samples: improvements.len() as u64,
        out_of_sample_days: evaluated_days.len() as u64,
        baseline_mean_after_cost_pnl_micros: (!baseline.is_empty())
            .then(|| mean(baseline.iter().copied())),
        challenger_mean_after_cost_pnl_micros: (!baseline.is_empty()).then_some(0.0),
        mean_improvement_micros: (!improvements.is_empty())
            .then(|| mean(improvements.iter().copied())),
        improvement_lower_95_micros: lower,
        cumulative_improvement_micros,
        maximum_single_day_improvement_share: maximum_day_share,
        disposition,
        reason_codes: reasons,
    }
}

/// Validates that an activation can only contain human-reviewed, SIM-only safety tightening.
///
/// # Errors
///
/// Rejects malformed identities, same-day learning, duplicate rules, unsupported actions, and
/// attempts to grant broader execution authority.
pub fn validate_trade_learner_activation(
    activation: &TradeLearnerActivation,
) -> Result<(), TradeLearningError> {
    let invalid = |reason: &str| TradeLearningError::InvalidActivation(reason.to_owned());
    if activation.schema_version != TRADE_LEARNER_ACTIVATION_SCHEMA_VERSION
        || activation.activation_version != TRADE_LEARNER_ACTIVATION_VERSION
        || activation.authority != TRADE_LEARNER_ACTIVATION_AUTHORITY
        || activation.execution_scope != "SIM_SELECTION_BLOCK_ONLY"
        || activation.source_artifact_sha256.len() != 64
        || activation.reviewer.trim().len() < 2
        || activation.reason.trim().len() < 4
        || activation.effective_trading_date <= activation.trained_through
    {
        return Err(invalid("metadata or chronology failed closed"));
    }
    let expected = activation_id(
        &activation.source_artifact_sha256,
        activation.trained_through,
        activation.effective_trading_date,
        activation.activated_at,
        &activation.rules,
    );
    if activation.activation_id != expected {
        return Err(invalid("content identity mismatch"));
    }
    let mut recommendations = BTreeSet::new();
    for rule in &activation.rules {
        if !recommendations.insert(&rule.recommendation_id)
            || rule.recommendation_id.len() != 32
            || rule.learner != TradeLearnerKind::Structure
            || rule.action != LearnerRecommendationAction::BlockProfile
            || rule.segment.trim().is_empty()
        {
            return Err(invalid("rule is duplicated or exceeds bounded authority"));
        }
    }
    Ok(())
}

#[must_use]
pub fn activation_id(
    source_artifact_sha256: &str,
    trained_through: NaiveDate,
    effective_trading_date: NaiveDate,
    activated_at: DateTime<Utc>,
    rules: &[TradeLearnerPolicyRule],
) -> String {
    let rules = serde_json::to_vec(rules).unwrap_or_default();
    let identity = format!(
        "{TRADE_LEARNER_ACTIVATION_VERSION}|{source_artifact_sha256}|{trained_through}|{effective_trading_date}|{}|{}",
        activated_at.to_rfc3339(),
        hex_digest(&rules),
    );
    hex_digest(identity.as_bytes())[..32].to_owned()
}

#[must_use]
pub fn activation_blocks_structure(
    activation: Option<&TradeLearnerActivation>,
    structure: &str,
) -> bool {
    activation.is_some_and(|activation| {
        activation.rules.iter().any(|rule| {
            rule.learner == TradeLearnerKind::Structure
                && rule.action == LearnerRecommendationAction::BlockProfile
                && rule.segment == structure
        })
    })
}

fn hex_digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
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

#[allow(clippy::cast_precision_loss)]
fn conservative_upper_95(values: &[f64]) -> Option<f64> {
    if values.len() < 2 {
        return None;
    }
    let average = mean(values.iter().copied());
    let variance = values
        .iter()
        .map(|value| (value - average).powi(2))
        .sum::<f64>()
        / (values.len() - 1) as f64;
    Some(average + 1.96 * (variance / values.len() as f64).sqrt())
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

    #[test]
    fn negative_structure_requires_chronological_walk_forward_evidence() {
        let mut episodes = Vec::new();
        for day in 1..=10 {
            for sample in 0..10 {
                let mut item = episode(&format!("day-{day}-sample-{sample}"));
                item.trading_date = NaiveDate::from_ymd_opt(2026, 9, day).unwrap();
                item.opened_at = Utc.with_ymd_and_hms(2026, 9, day, 14, 30, 0).unwrap();
                item.closed_at = item.opened_at + chrono::Duration::seconds(90);
                item.result = "LOSS".to_owned();
                item.pnl_micros = -20_000_000;
                episodes.push(item);
            }
        }
        let artifact = compile_trade_learners(
            &episodes,
            NaiveDate::from_ymd_opt(2026, 9, 10).unwrap(),
            30,
            5,
        )
        .unwrap();
        let recommendation = artifact
            .recommendations
            .iter()
            .find(|item| item.learner == TradeLearnerKind::Structure)
            .unwrap();
        assert_eq!(
            recommendation.qualification.disposition,
            LearnerQualificationDisposition::QualifiedForReview
        );
        assert_eq!(recommendation.qualification.out_of_sample_days, 5);
        assert_eq!(recommendation.qualification.out_of_sample_samples, 50);
        assert!(recommendation.activation_eligible);
    }

    #[test]
    fn activation_is_identity_bound_and_can_only_block_structures() {
        let activated_at = Utc.with_ymd_and_hms(2026, 9, 25, 22, 0, 0).unwrap();
        let rules = vec![TradeLearnerPolicyRule {
            recommendation_id: "0123456789abcdef0123456789abcdef".to_owned(),
            learner: TradeLearnerKind::Structure,
            segment: "BULL_CALL_DEBIT".to_owned(),
            action: LearnerRecommendationAction::BlockProfile,
        }];
        let source = "a".repeat(64);
        let trained = NaiveDate::from_ymd_opt(2026, 9, 25).unwrap();
        let effective = NaiveDate::from_ymd_opt(2026, 9, 28).unwrap();
        let activation = TradeLearnerActivation {
            schema_version: TRADE_LEARNER_ACTIVATION_SCHEMA_VERSION,
            activation_version: TRADE_LEARNER_ACTIVATION_VERSION.to_owned(),
            activation_id: activation_id(&source, trained, effective, activated_at, &rules),
            source_artifact_sha256: source,
            trained_through: trained,
            effective_trading_date: effective,
            activated_at,
            reviewer: "operator".to_owned(),
            reason: "verified walk-forward loss avoidance".to_owned(),
            rules,
            execution_scope: "SIM_SELECTION_BLOCK_ONLY".to_owned(),
            authority: TRADE_LEARNER_ACTIVATION_AUTHORITY.to_owned(),
        };
        validate_trade_learner_activation(&activation).unwrap();
        assert!(activation_blocks_structure(
            Some(&activation),
            "BULL_CALL_DEBIT"
        ));
        assert!(!activation_blocks_structure(
            Some(&activation),
            "BEAR_PUT_DEBIT"
        ));
        let mut tampered = activation;
        tampered.rules[0].segment = "BEAR_PUT_DEBIT".to_owned();
        assert!(validate_trade_learner_activation(&tampered).is_err());
    }
}
