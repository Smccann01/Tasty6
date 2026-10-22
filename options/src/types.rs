use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tasty6_core::{
    CandidateId, ConfigHash, EvidenceAuthorityLevel, MoverObservationId, PredictionId,
    ScenarioSetId, SnapshotId, SpreadEvaluationId,
};

pub const MICROS_PER_DOLLAR: i64 = 1_000_000;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OptionRight {
    Call,
    Put,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CandidateInputAuthority {
    Fresh,
    ResearchOnlyStale,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SpreadKind {
    BullCallDebit,
    BullPutCredit,
    BearPutDebit,
    BearCallCredit,
    CallCalendarDebit,
    PutCalendarDebit,
    IronCondor,
    IronButterfly,
    CallButterfly,
    PutButterfly,
}

impl SpreadKind {
    #[must_use]
    pub fn from_label(label: &str) -> Option<Self> {
        match label {
            "BULL_CALL_DEBIT" => Some(Self::BullCallDebit),
            "BULL_PUT_CREDIT" => Some(Self::BullPutCredit),
            "BEAR_PUT_DEBIT" => Some(Self::BearPutDebit),
            "BEAR_CALL_CREDIT" => Some(Self::BearCallCredit),
            "CALL_CALENDAR_DEBIT" => Some(Self::CallCalendarDebit),
            "PUT_CALENDAR_DEBIT" => Some(Self::PutCalendarDebit),
            "IRON_CONDOR" => Some(Self::IronCondor),
            "IRON_BUTTERFLY" => Some(Self::IronButterfly),
            "CALL_BUTTERFLY" => Some(Self::CallButterfly),
            "PUT_BUTTERFLY" => Some(Self::PutButterfly),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_label(self) -> &'static str {
        match self {
            Self::BullCallDebit => "BULL_CALL_DEBIT",
            Self::BullPutCredit => "BULL_PUT_CREDIT",
            Self::BearPutDebit => "BEAR_PUT_DEBIT",
            Self::BearCallCredit => "BEAR_CALL_CREDIT",
            Self::CallCalendarDebit => "CALL_CALENDAR_DEBIT",
            Self::PutCalendarDebit => "PUT_CALENDAR_DEBIT",
            Self::IronCondor => "IRON_CONDOR",
            Self::IronButterfly => "IRON_BUTTERFLY",
            Self::CallButterfly => "CALL_BUTTERFLY",
            Self::PutButterfly => "PUT_BUTTERFLY",
        }
    }

    #[must_use]
    pub const fn is_vertical(self) -> bool {
        matches!(
            self,
            Self::BullCallDebit | Self::BullPutCredit | Self::BearPutDebit | Self::BearCallCredit
        )
    }

    #[must_use]
    pub const fn allows_residual_long(self) -> bool {
        self.is_vertical()
    }

    #[must_use]
    pub const fn is_range_structure(self) -> bool {
        matches!(
            self,
            Self::CallCalendarDebit
                | Self::PutCalendarDebit
                | Self::IronCondor
                | Self::IronButterfly
                | Self::CallButterfly
                | Self::PutButterfly
        )
    }

    #[must_use]
    pub const fn is_credit(self) -> bool {
        matches!(
            self,
            Self::BullPutCredit | Self::BearCallCredit | Self::IronCondor | Self::IronButterfly
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PriceEffect {
    Debit,
    Credit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LegSide {
    Long,
    Short,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OptionQuote {
    pub symbol: String,
    pub underlying_symbol: String,
    pub expiration: String,
    #[serde(default)]
    pub days_to_expiration: i32,
    pub right: OptionRight,
    pub strike_micros: i64,
    pub bid_micros: i64,
    pub ask_micros: i64,
    pub multiplier: u32,
    pub liquidity_score: f64,
    /// Signed contract delta when greeks are fresh. Missing means strike pick falls back to spot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta: Option<f64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SpreadLeg {
    pub symbol: String,
    pub side: LegSide,
    pub right: OptionRight,
    pub strike_micros: i64,
    pub quantity: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpreadCandidate {
    pub candidate_id: CandidateId,
    pub prediction_id: PredictionId,
    pub snapshot_id: SnapshotId,
    pub kind: SpreadKind,
    pub underlying_symbol: String,
    pub expiration: String,
    pub multiplier: u32,
    /// Source of truth for every defined-risk structure. Two-leg verticals still emit
    /// `[long, short]`; butterflies put quantity 2 on the short strike.
    pub legs: Vec<SpreadLeg>,
    pub price_effect: PriceEffect,
    pub entry_price_micros: i64,
    pub opening_cash_per_share_micros: i64,
    pub width_micros: i64,
    pub breakeven_micros: i64,
    pub max_loss_micros: i64,
    pub max_profit_micros: i64,
    pub entry_fees_micros: i64,
    pub exit_fees_micros: i64,
    pub fill_uncertainty_micros: i64,
    pub liquidity_score: f64,
    pub generator_version: String,
    pub cost_policy_version: String,
}

impl SpreadCandidate {
    /// First long contract in the package.
    ///
    /// # Panics
    ///
    /// Panics when `legs` has no long contract. Generators never emit that state.
    #[must_use]
    pub fn long_leg(&self) -> &SpreadLeg {
        self.legs
            .iter()
            .find(|leg| leg.side == LegSide::Long)
            .expect("defined-risk candidate requires a long leg")
    }

    /// First short contract in the package.
    ///
    /// # Panics
    ///
    /// Panics when `legs` has no short contract. Generators never emit that state.
    #[must_use]
    pub fn short_leg(&self) -> &SpreadLeg {
        self.legs
            .iter()
            .find(|leg| leg.side == LegSide::Short)
            .expect("defined-risk candidate requires a short leg")
    }

    #[must_use]
    pub fn contract_count(&self) -> u32 {
        self.legs.iter().map(|leg| leg.quantity).sum()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpreadGenerationConfig {
    pub enabled_kinds: Vec<SpreadKind>,
    pub maximum_width_micros: i64,
    pub maximum_loss_micros: i64,
    pub maximum_leg_quote_width_micros: i64,
    pub minimum_liquidity_score: f64,
    pub entry_fee_micros_per_leg: i64,
    pub exit_fee_micros_per_leg: i64,
    pub maximum_candidates: usize,
    pub generator_version: String,
    pub cost_policy_version: String,
    /// Spot used to place iron/fly/butterfly wings. `None` infers ATM from put/call mids.
    #[serde(default)]
    pub underlying_price_micros: Option<i64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CandidateRejection {
    pub kind: SpreadKind,
    pub first_symbol: String,
    pub second_symbol: String,
    pub reason_codes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CandidateGenerationResult {
    pub candidates: Vec<SpreadCandidate>,
    pub rejections: Vec<CandidateRejection>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScenarioStep {
    pub elapsed_minutes: u32,
    pub underlying_price_micros: i64,
    pub iv_change: f64,
    pub skew_change: f64,
    pub liquidity_regime: String,
    /// Conservative fill-model output for selling an option (closing a long leg).
    pub leg_sell_fill_micros: BTreeMap<String, i64>,
    /// Conservative fill-model output for buying an option (covering a short leg).
    pub leg_buy_fill_micros: BTreeMap<String, i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScenarioPath {
    pub scenario_id: String,
    pub probability: f64,
    pub steps: Vec<ScenarioStep>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScenarioSet {
    pub scenario_set_id: ScenarioSetId,
    pub prediction_id: PredictionId,
    pub snapshot_id: SnapshotId,
    pub underlying_symbol: String,
    pub decision_timestamp: DateTime<Utc>,
    pub horizon_seconds: u32,
    pub config_hash: ConfigHash,
    /// Causal generation time. Replay producers set this from the decision clock, never wall time.
    pub generated_at: DateTime<Utc>,
    pub underlying_model_version: String,
    pub volatility_model_version: String,
    pub repricer_version: String,
    pub fill_model_version: String,
    pub scenario_set_version: String,
    pub paths: Vec<ScenarioPath>,
}

impl ScenarioSet {
    #[must_use]
    pub fn expected_id(&self) -> ScenarioSetId {
        ScenarioSetId::derived(&format!(
            "scenario-set/{}/{}/{}",
            self.prediction_id, self.snapshot_id, self.config_hash.0
        ))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InvalidationDirection {
    UnderlyingBelow,
    UnderlyingAbove,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InvalidationRule {
    pub direction: InvalidationDirection,
    pub threshold_micros: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExitPolicy {
    pub profit_target_return_on_risk: Option<f64>,
    pub stop_loss_return_on_risk: Option<f64>,
    pub invalidation: Option<InvalidationRule>,
    pub time_stop_minutes: u32,
    pub policy_version: String,
    /// Seconds before stop or invalidation may fire. `0` preserves research fixtures.
    #[serde(default)]
    pub grace_seconds: u32,
    /// Consecutive in-stop steps required before `StopLoss`. Defaults to one.
    #[serde(default = "default_stop_confirmation_steps")]
    pub stop_confirmation_steps: u32,
}

const fn default_stop_confirmation_steps() -> u32 {
    1
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExitReason {
    ProfitTarget,
    StopLoss,
    Invalidation,
    TimeStop,
    Horizon,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScenarioOutcome {
    pub scenario_id: String,
    pub probability: f64,
    pub exit_reason: ExitReason,
    pub exit_minute: u32,
    pub pnl_micros: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PnlQuantiles {
    pub p05_micros: i64,
    pub p25_micros: i64,
    pub p50_micros: i64,
    pub p75_micros: i64,
    pub p95_micros: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpreadEvaluation {
    pub evaluation_id: SpreadEvaluationId,
    pub candidate: SpreadCandidate,
    pub exit_policy_version: String,
    pub scenario_set_version: String,
    pub scenario_set_id: ScenarioSetId,
    pub authority_level: EvidenceAuthorityLevel,
    pub expected_pnl_micros: f64,
    pub median_pnl_micros: i64,
    pub probability_target: f64,
    pub probability_stop: f64,
    pub probability_invalidation: f64,
    pub probability_time_exit: f64,
    pub probability_max_profit: f64,
    pub probability_max_loss: f64,
    pub pnl_quantiles: PnlQuantiles,
    pub expected_shortfall_05_micros: f64,
    pub expected_return_on_risk: f64,
    pub downside_adjusted_expectancy: Option<f64>,
    pub outcomes: Vec<ScenarioOutcome>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RankingWeights {
    pub expected_value: f64,
    pub return_on_risk: f64,
    pub target_probability: f64,
    pub tail_risk_penalty: f64,
    pub fill_uncertainty_penalty: f64,
    pub liquidity_penalty: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RankingPolicy {
    pub minimum_expected_pnl_micros: f64,
    pub minimum_return_on_risk: f64,
    pub minimum_liquidity_score: f64,
    pub maximum_loss_micros: i64,
    pub maximum_fill_uncertainty_micros: i64,
    pub weights: RankingWeights,
    pub policy_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RankedComponentValues {
    pub normalized_expected_value: f64,
    pub normalized_return_on_risk: f64,
    pub target_probability: f64,
    pub normalized_tail_risk: f64,
    pub normalized_fill_uncertainty: f64,
    pub normalized_liquidity_penalty: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BalancedScore {
    pub candidate_id: CandidateId,
    pub total: f64,
    pub components: RankedComponentValues,
    pub weighted_contributions: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RankingRejection {
    pub candidate_id: CandidateId,
    pub reason_codes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpreadRankings {
    pub policy_version: String,
    pub eligible_candidate_ids: Vec<CandidateId>,
    pub rejected: Vec<RankingRejection>,
    pub pareto_frontier: Vec<CandidateId>,
    pub highest_expected_value: Option<CandidateId>,
    pub best_risk_efficiency: Option<CandidateId>,
    pub best_downside_adjusted: Option<CandidateId>,
    pub best_balanced: Option<CandidateId>,
    pub balanced_scores: Vec<BalancedScore>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CandidateRunInput {
    pub prediction_id: PredictionId,
    pub snapshot_id: SnapshotId,
    pub mover_observation_id: Option<MoverObservationId>,
    pub decision_timestamp: DateTime<Utc>,
    pub authority: CandidateInputAuthority,
    pub quotes: Vec<OptionQuote>,
    pub generation_config: SpreadGenerationConfig,
    pub scenario_set: ScenarioSet,
    pub exit_policy: ExitPolicy,
    pub ranking_policy: RankingPolicy,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CandidateRunOutput {
    pub generation: CandidateGenerationResult,
    pub evaluations: Vec<SpreadEvaluation>,
    pub rankings: SpreadRankings,
}
