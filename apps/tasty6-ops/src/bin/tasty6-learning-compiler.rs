use anyhow::{Context, Result, bail};
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use clap::Parser;
use journal::JournalReader;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufReader, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use tasty6_tastycast::intelligence::{
    BARRIER_ROUTER_AUTHORITY, BarrierRouterSlice, BoostedBinaryModel, BoostedRegressionModel,
    COMPETING_RISK_AUTHORITY, CONDITIONAL_HAZARD_AUTHORITY, CONDITIONAL_HAZARD_SCHEMA_VERSION,
    CompetingRiskBin, DecisionStump, JOINT_PRICE_IV_AUTHORITY, MARKET_STATE_VERSION,
};
use tasty6_tastycast::v4_campaign::{
    CampaignComplexitySnapshot, CampaignSafetySnapshot, V4_CAMPAIGN_STATE_AUTHORITY,
    campaign_state_from_evaluation, evaluate_v4_campaign, parse_v4_campaign_manifest,
};
use tasty6_tastycast::v4_skill::{
    SKILL_MATRIX_AUTHORITY, SkillObservation, build_residual_correlation, build_skill_matrix,
    residual_correlation_artifact, skill_matrix_artifact,
};
use tasty6_tastycast::{
    AdaptiveConformalCalibrator, AdaptiveDirectionCalibrator, BARRIER_HAZARD_AUTHORITY,
    BARRIER_HAZARD_MODEL_SCHEMA_VERSION, BARRIER_HAZARD_MODEL_VERSION, BARRIER_TIME_GRID_SECONDS,
    BarrierHazardBin, BarrierHazardInterval, BarrierHazardModelArtifact, BarrierRouterArtifact,
    BarrierSide, CompetingRiskModelArtifact, FeatureConditionedHazardArtifact,
    JointPriceIvModelArtifact, ReturnQuantiles,
};
use tasty6_wave::{
    TRADE_LEARNER_ARTIFACT_MARKER_VERSION, TRADE_MULTI_LEARNER_AUTHORITY,
    TRADE_MULTI_LEARNER_VERSION, TradeLearnerArtifactMarker, TradeLearningEpisode,
    compile_trade_learners,
};

const LEARNING_SCHEMA_VERSION: u16 = 11;
const MAX_FORECAST_EXAMPLES: i64 = 250_000;
const MAX_FORECAST_EXAMPLES_PER_BUCKET: i64 = 5_000;
const MAX_MODEL_FORECAST_EXAMPLES: i64 = 250_000;
const MAX_BARRIER_EXAMPLES: i64 = 100_000;
const MAX_BARRIER_EXAMPLES_PER_BUCKET: i64 = 2_000;
const MAX_TRADE_EXAMPLES: i64 = 100_000;
const MAX_COMPATIBILITY_EXAMPLES: i64 = 250_000;
const MAX_COMPATIBILITY_EXAMPLES_PER_STRUCTURE: i64 = 20_000;
const MAX_COUNTERFACTUAL_TRADE_EXAMPLES: i64 = 100_000;
const MAX_INPUT_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const MAX_LEARNING_DATABASE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_DAILY_REPORTS: usize = 366;
const CONFORMAL_VERSION: &str = "TASTYCAST_ADAPTIVE_CONFORMAL_V2";
const MINIMUM_CONFORMAL_SAMPLES: usize = 30;
const MAXIMUM_CONFORMAL_SAMPLES_PER_HORIZON: usize = 512;
const DIRECTION_CALIBRATION_VERSION: &str = "TASTYCAST_DIRECTION_CALIBRATION_V2_PRIOR_DAY_MONOTONE";
const MINIMUM_DIRECTION_SAMPLES: usize = 30;
const MAXIMUM_DIRECTION_SAMPLES_PER_HORIZON: usize = 512;
const HAZARD_THINNING_POLICY_VERSION: &str = "SYMBOL_SIDE_DISTANCE_60_SECOND_BUCKET_V1";
const CONDITIONAL_HAZARD_MODEL_VERSION: &str = "TASTYCAST_FEATURE_CONDITIONED_STUMP_HAZARD_V1";
const CONDITIONAL_HAZARD_MINIMUM_ROWS: usize = 100;
const CONDITIONAL_HAZARD_MAXIMUM_STUMPS: usize = 32;
const CONDITIONAL_HAZARD_LEARNING_RATE: f64 = 0.20;
const AFTER_COST_EDGE_VERSION: &str = "TASTY6_AFTER_COST_EDGE_CALIBRATION_V1";
const AFTER_COST_EDGE_AUTHORITY: &str = "SHADOW_ONLY_NO_EXECUTION_AUTHORITY";
const AFTER_COST_EDGE_MINIMUM_SAMPLES: u64 = 100;
const AFTER_COST_EDGE_MINIMUM_DAYS: u64 = 5;
const AFTER_COST_EDGE_PRIOR_STRENGTH: f64 = 20.0;
const TRADE_LEARNER_MINIMUM_SAMPLES: u64 = 30;
const TRADE_LEARNER_MINIMUM_DAYS: u64 = 5;

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-learning-compiler",
    about = "Compile transient session evidence into a bounded, cross-session learning store"
)]
struct Arguments {
    /// Completed read-only session root containing tastycast journals and a storage report.
    session_root: PathBuf,
    /// Shared bounded learning directory.
    #[arg(long, default_value = "data/learning")]
    learning_root: PathBuf,
    /// Local market trading date in YYYY-MM-DD form.
    #[arg(long)]
    trading_date: String,
    /// Optional shared completed-SIM-trade ledger.
    #[arg(long)]
    trade_ledger_file: Option<PathBuf>,
    /// Immutable V3.1 campaign definition. Omit it for sessions excluded from the frozen campaign.
    #[arg(long)]
    strike_campaign_manifest: Option<PathBuf>,
    /// Optional V4 campaign manifest. Evaluation is research-only and cannot self-promote.
    #[arg(long)]
    v4_campaign_manifest: Option<PathBuf>,
    /// Rebuild only the bounded trade-learner artifact from the existing learning database.
    #[arg(long, default_value_t = false)]
    rebuild_trade_learners_only: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StrikeCampaignManifest {
    schema_version: u16,
    campaign_id: String,
    status: String,
    start_date: String,
    control: String,
    challenger: String,
    primary_metric: String,
    minimum_skill: f64,
    interim_review_days: Vec<u64>,
    primary_review_day: u64,
    bootstrap_replicates: u64,
    alpha: f64,
    touch_time_tolerance: f64,
    segmentation: Vec<String>,
    sampling_policy_version: String,
    thinning_policy_version: String,
    code_identity_policy: String,
    configuration_identity_policy: String,
}

#[derive(Clone, Debug)]
struct StrikeCampaignIdentity {
    manifest: StrikeCampaignManifest,
    sha256: String,
}

#[derive(Debug, Serialize)]
struct LearningBundleMarker {
    schema_version: u16,
    status: &'static str,
    session: String,
    trading_date: String,
    compiled_at: DateTime<Utc>,
    forecast_examples_seen: u64,
    forecast_outcomes_seen: u64,
    unmatched_outcomes: u64,
    completed_trades_seen: u64,
    retained_forecast_examples: u64,
    retained_barrier_examples: u64,
    retained_trade_examples: u64,
    compatibility_examples_seen: u64,
    retained_compatibility_examples: u64,
    counterfactual_trades_seen: u64,
    retained_counterfactual_trades: u64,
    forecast_journal_sha256: String,
    outcome_journal_sha256: String,
    storage_report_sha256: String,
    learning_database_sha256: String,
    trade_learning_episodes: u64,
    trade_multi_learner_sha256: String,
    trade_multi_learner_version: &'static str,
    trade_multi_learner_authority: &'static str,
    compiler_version: &'static str,
}

#[derive(Clone, Debug)]
struct StrikeEvidenceRow {
    trading_date: String,
    symbol: String,
    regime: String,
    time_bucket: String,
    horizon_seconds: u32,
    side: String,
    distance_label: String,
    analytical_probability: f64,
    challenger_probability: f64,
    touched: bool,
    first_touch_seconds: Option<f64>,
    analytical_touch_time_p50_seconds: Option<f64>,
    challenger_touch_time_p50_seconds: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StrikeModelComparison {
    segment: String,
    samples: u64,
    evidence_days: u64,
    evidence_status: &'static str,
    analytical_brier: f64,
    challenger_brier: f64,
    brier_skill_score: Option<f64>,
    brier_delta: f64,
    brier_delta_ci95_lower: Option<f64>,
    brier_delta_ci95_upper: Option<f64>,
    analytical_touch_time_mae_seconds: Option<f64>,
    challenger_touch_time_mae_seconds: Option<f64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AfterCostEdgeArtifact {
    schema_version: u16,
    model_version: &'static str,
    authority: &'static str,
    generated_at: DateTime<Utc>,
    source_lane: &'static str,
    minimum_samples: u64,
    minimum_evidence_days: u64,
    segments: Vec<AfterCostEdgeSegment>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AfterCostEdgeSegment {
    segment: String,
    hierarchy: String,
    samples: u64,
    evidence_days: u64,
    wins: u64,
    win_rate: f64,
    mean_after_cost_pnl_micros: f64,
    average_win_micros: Option<f64>,
    average_loss_micros: Option<f64>,
    shrunk_after_cost_edge_micros: f64,
    conservative_edge_lower_95_micros: Option<f64>,
    status: &'static str,
}

#[derive(Default)]
struct AfterCostEdgeAccumulator {
    hierarchy: String,
    days: BTreeSet<String>,
    pnls: Vec<f64>,
    wins: u64,
    win_sum: f64,
    losses: u64,
    loss_sum: f64,
}

#[allow(clippy::too_many_lines)]
fn main() -> Result<()> {
    let arguments = Arguments::parse();
    validate_date(&arguments.trading_date)?;
    if arguments.rebuild_trade_learners_only {
        fs::create_dir_all(&arguments.learning_root)?;
        let database = arguments.learning_root.join("learning.sqlite");
        let connection = Connection::open(&database)?;
        initialize_schema(&connection)?;
        let fallback = NaiveDate::parse_from_str(&arguments.trading_date, "%Y-%m-%d")?;
        let (episode_count, artifact_path) =
            publish_trade_multi_learner_artifact(&connection, &arguments.learning_root, fallback)?;
        println!(
            "TRADE_MULTI_LEARNER_REBUILT episodes={episode_count} artifact={}",
            artifact_path.display()
        );
        return Ok(());
    }
    let strike_campaign = arguments
        .strike_campaign_manifest
        .as_deref()
        .map(load_strike_campaign_manifest)
        .transpose()?;
    let session_root = arguments.session_root.canonicalize().with_context(|| {
        format!(
            "session root {} is unavailable",
            arguments.session_root.display()
        )
    })?;
    let forecast_journal = session_root.join("tastycast/forecasts.t6j");
    let outcome_journal = session_root.join("tastycast/forecast-outcomes.t6j");
    let model_forecast_journal = session_root.join("tastycast/model-forecasts.t6j");
    let storage_report = session_root.join("session-storage-report.json");
    validate_input(&forecast_journal)?;
    validate_input(&outcome_journal)?;
    validate_input(&storage_report)?;

    fs::create_dir_all(&arguments.learning_root)?;
    fs::create_dir_all(arguments.learning_root.join("daily"))?;
    let database = arguments.learning_root.join("learning.sqlite");
    let mut connection = Connection::open(&database)?;
    initialize_schema(&connection)?;
    let transaction = connection.transaction()?;
    let forecasts = import_forecasts(&transaction, &forecast_journal, &arguments.trading_date)?;
    if model_forecast_journal.is_file() {
        validate_input(&model_forecast_journal)?;
        import_model_forecasts(
            &transaction,
            &model_forecast_journal,
            &arguments.trading_date,
        )?;
    }
    let (outcomes, unmatched_outcomes) = import_outcomes(&transaction, &outcome_journal)?;
    if unmatched_outcomes > 0 {
        bail!("{unmatched_outcomes} forecast outcomes have no causal forecast example")
    }
    let mut trade_ids = arguments
        .trade_ledger_file
        .as_deref()
        .filter(|path| path.is_file())
        .map(|path| import_trades(&transaction, path))
        .transpose()?
        .unwrap_or_default();
    trade_ids.extend(import_position_journals(&transaction, &session_root)?);
    let trades = u64::try_from(trade_ids.len())?;
    let compatibility =
        import_compatibility_journals(&transaction, &session_root, &arguments.trading_date)?;
    let counterfactual_trades = import_counterfactual_journals(&transaction, &session_root)?;
    prune_learning_store(&transaction)?;
    rebuild_skill_maps(&transaction)?;
    rebuild_skill_matrix_v4(&transaction)?;
    transaction.commit()?;
    connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA incremental_vacuum;")?;
    rebuild_conformal_state(&connection, &arguments.learning_root)?;
    rebuild_direction_state(&connection, &arguments.learning_root)?;
    rebuild_barrier_hazard_model(&connection, &arguments.learning_root, &database)?;
    rebuild_conditional_hazard_model(&connection, &arguments.learning_root, &database)?;
    rebuild_competing_risk_model(&connection, &arguments.learning_root, &database)?;
    rebuild_barrier_router(&connection, &arguments.learning_root, &database)?;
    rebuild_joint_price_iv_model(&connection, &arguments.learning_root, &database)?;
    publish_after_cost_edge_artifact(&connection, &arguments.learning_root)?;
    let fallback = NaiveDate::parse_from_str(&arguments.trading_date, "%Y-%m-%d")?;
    let (trade_learning_episode_count, trade_multi_learner_path) =
        publish_trade_multi_learner_artifact(&connection, &arguments.learning_root, fallback)?;
    if let Some(strike_campaign) = strike_campaign.as_ref() {
        let strike_evidence = strike_model_evidence_report(&connection, strike_campaign)?;
        atomic_json(
            &arguments.learning_root.join("strike-model-evidence.json"),
            &strike_evidence,
        )?;
    }
    publish_v4_skill_artifacts(&connection, &arguments.learning_root)?;
    publish_v4_campaign_state(
        &connection,
        &arguments.learning_root,
        arguments.v4_campaign_manifest.as_deref(),
    )?;

    let retained_forecasts = count_rows(&connection, "forecast_examples")?;
    let retained_barriers = count_rows(&connection, "barrier_examples")?;
    let retained_trades = count_rows(&connection, "trade_examples")?;
    let retained_compatibility = count_rows(&connection, "compatibility_examples")?;
    let retained_counterfactuals = count_rows(&connection, "counterfactual_trade_examples")?;
    let report = daily_report(
        &connection,
        &arguments.trading_date,
        forecasts,
        outcomes,
        trades,
        compatibility,
    )?;
    let report_path = arguments
        .learning_root
        .join("daily")
        .join(format!("{}.json", arguments.trading_date));
    atomic_json(&report_path, &report)?;
    prune_daily_reports(&arguments.learning_root.join("daily"))?;

    enforce_database_size(&connection, &database, MAX_LEARNING_DATABASE_BYTES)?;

    let marker = LearningBundleMarker {
        schema_version: LEARNING_SCHEMA_VERSION,
        status: "LEARNING_BUNDLE_VERIFIED",
        session: session_root
            .file_name()
            .and_then(|value| value.to_str())
            .context("session root has no valid name")?
            .to_owned(),
        trading_date: arguments.trading_date,
        compiled_at: Utc::now(),
        forecast_examples_seen: forecasts,
        forecast_outcomes_seen: outcomes,
        unmatched_outcomes,
        completed_trades_seen: trades,
        retained_forecast_examples: retained_forecasts,
        retained_barrier_examples: retained_barriers,
        retained_trade_examples: retained_trades,
        compatibility_examples_seen: compatibility,
        retained_compatibility_examples: retained_compatibility,
        counterfactual_trades_seen: counterfactual_trades,
        retained_counterfactual_trades: retained_counterfactuals,
        forecast_journal_sha256: sha256_file(&forecast_journal)?,
        outcome_journal_sha256: sha256_file(&outcome_journal)?,
        storage_report_sha256: sha256_file(&storage_report)?,
        learning_database_sha256: sha256_file(&database)?,
        trade_learning_episodes: trade_learning_episode_count,
        trade_multi_learner_sha256: sha256_file(&trade_multi_learner_path)?,
        trade_multi_learner_version: TRADE_MULTI_LEARNER_VERSION,
        trade_multi_learner_authority: TRADE_MULTI_LEARNER_AUTHORITY,
        compiler_version: env!("CARGO_PKG_VERSION"),
    };
    atomic_json(&session_root.join("learning-bundle-verified.json"), &marker)?;
    atomic_json(&arguments.learning_root.join("latest-bundle.json"), &marker)?;
    println!(
        "LEARNING_BUNDLE_VERIFIED forecasts={forecasts} outcomes={outcomes} trades={trades} compatibility={compatibility} counterfactual_trades={counterfactual_trades} retained_forecasts={retained_forecasts} retained_barriers={retained_barriers} retained_trades={retained_trades} retained_compatibility={retained_compatibility} retained_counterfactuals={retained_counterfactuals}"
    );
    Ok(())
}

fn load_strike_campaign_manifest(path: &Path) -> Result<StrikeCampaignIdentity> {
    validate_input(path)?;
    let bytes = fs::read(path)?;
    let manifest: StrikeCampaignManifest = serde_json::from_slice(&bytes)
        .with_context(|| format!("invalid strike campaign manifest {}", path.display()))?;
    validate_date(&manifest.start_date)?;
    if manifest.schema_version != 1
        || manifest.campaign_id != "TASTYCAST_V3_1_CAMPAIGN_001"
        || manifest.status != "FROZEN"
        || manifest.control != "TASTYCAST_BARRIER_ANALYTICAL_V1"
        || manifest.challenger != BARRIER_HAZARD_MODEL_VERSION
        || manifest.primary_metric != "BRIER_SKILL_SCORE"
        || (manifest.minimum_skill - 0.03).abs() > f64::EPSILON
        || manifest.interim_review_days != [10, 20]
        || manifest.primary_review_day != 40
        || manifest.bootstrap_replicates != 2_000
        || (manifest.alpha - 0.05).abs() > f64::EPSILON
        || (manifest.touch_time_tolerance - 0.05).abs() > f64::EPSILON
        || manifest.sampling_policy_version != "TASTY6_COUNTERFACTUAL_STRATIFIED_HASH_V2"
        || manifest.thinning_policy_version != HAZARD_THINNING_POLICY_VERSION
        || manifest.code_identity_policy != "RELEASE_BINARY_SHA256_RECORDED_PER_SESSION"
        || manifest.configuration_identity_policy != "CAMPAIGN_MANIFEST_SHA256"
        || manifest.segmentation.is_empty()
    {
        bail!("strike campaign manifest does not match the frozen V3.1 campaign contract")
    }
    Ok(StrikeCampaignIdentity {
        manifest,
        sha256: hex::encode(Sha256::digest(&bytes)),
    })
}

#[allow(clippy::too_many_lines)]
fn initialize_schema(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=FULL;
         PRAGMA foreign_keys=ON;
         PRAGMA auto_vacuum=INCREMENTAL;
         CREATE TABLE IF NOT EXISTS metadata (
           key TEXT PRIMARY KEY,
           value TEXT NOT NULL
         );
         INSERT INTO metadata(key, value) VALUES('schema_version', '7')
           ON CONFLICT(key) DO NOTHING;
         CREATE TABLE IF NOT EXISTS forecast_examples (
           forecast_id TEXT NOT NULL,
           horizon_seconds INTEGER NOT NULL,
           session_id TEXT NOT NULL,
           trading_date TEXT NOT NULL,
           symbol TEXT NOT NULL,
           decision_timestamp TEXT NOT NULL,
           ensemble_version TEXT NOT NULL,
           config_hash TEXT NOT NULL,
           regime TEXT NOT NULL,
           quality TEXT NOT NULL,
           probability_up REAL NOT NULL,
           expected_return REAL NOT NULL,
           direction_agreement REAL NOT NULL,
           forecast_dispersion REAL NOT NULL,
           sample_rank INTEGER NOT NULL,
           forecast_payload_zstd BLOB NOT NULL,
           outcome_timestamp TEXT,
           realized_return REAL,
           source_atm_iv REAL,
           outcome_atm_iv REAL,
           realized_iv_change_points REAL,
           realized_skew_change REAL,
           maximum_favorable_excursion REAL,
           maximum_adverse_excursion REAL,
           realized_path_volatility REAL,
           brier_score REAL,
           log_loss REAL,
           mean_quantile_loss REAL,
           approximate_crps REAL,
           p10_p90_covered INTEGER,
           p25_p75_covered INTEGER,
           outcome_payload_zstd BLOB,
           PRIMARY KEY(forecast_id, horizon_seconds)
         );
         CREATE INDEX IF NOT EXISTS forecast_examples_date_idx
           ON forecast_examples(trading_date, horizon_seconds, regime);
         CREATE TABLE IF NOT EXISTS trade_examples (
           trade_id TEXT PRIMARY KEY,
           trading_date TEXT NOT NULL,
           symbol TEXT NOT NULL,
           structure TEXT NOT NULL,
           prediction_id TEXT NOT NULL,
           candidate_id TEXT NOT NULL,
           result TEXT NOT NULL,
           pnl_micros INTEGER NOT NULL,
           return_on_defined_risk REAL,
           sample_rank INTEGER NOT NULL,
           trade_payload_zstd BLOB NOT NULL
         );
         CREATE INDEX IF NOT EXISTS trade_examples_date_idx
           ON trade_examples(trading_date, structure);
         CREATE TABLE IF NOT EXISTS forecast_skill (
           horizon_seconds INTEGER NOT NULL,
           regime TEXT NOT NULL,
           sample_count INTEGER NOT NULL,
           mean_brier REAL,
           mean_log_loss REAL,
           mean_quantile_loss REAL,
           mean_crps REAL,
           p10_p90_coverage REAL,
           p25_p75_coverage REAL,
           PRIMARY KEY(horizon_seconds, regime)
         );
         CREATE TABLE IF NOT EXISTS trade_skill (
           structure TEXT PRIMARY KEY,
           sample_count INTEGER NOT NULL,
           wins INTEGER NOT NULL,
           win_rate REAL,
           total_pnl_micros INTEGER NOT NULL,
           expectancy_micros REAL
         );
         CREATE TABLE IF NOT EXISTS calibration_observations (
           forecast_id TEXT NOT NULL,
           horizon_seconds INTEGER NOT NULL,
           outcome_timestamp TEXT NOT NULL,
           raw_quantiles_json TEXT NOT NULL,
           served_quantiles_json TEXT NOT NULL,
           realized_return REAL NOT NULL,
           PRIMARY KEY(forecast_id, horizon_seconds)
         );
         CREATE TABLE IF NOT EXISTS barrier_examples (
           forecast_id TEXT NOT NULL,
           horizon_seconds INTEGER NOT NULL,
           side TEXT NOT NULL,
           normalized_distance REAL NOT NULL,
           barrier_price REAL NOT NULL,
           probability_touch REAL NOT NULL,
           probability_terminal_cross REAL NOT NULL,
           touched INTEGER NOT NULL,
           first_touch_seconds REAL,
           modeled_touch_time_p50_seconds REAL,
           challenger_probability_touch REAL,
           challenger_touch_time_p50_seconds REAL,
           challenger_authority TEXT,
           challenger_model_version TEXT,
           conditional_probability_touch REAL,
           conditional_model_version TEXT,
           routed_probability_touch REAL,
           router_version TEXT,
           brier_score REAL NOT NULL,
           trading_date TEXT NOT NULL DEFAULT '',
           feature_cutoff_timestamp TEXT NOT NULL DEFAULT '',
           censor_seconds INTEGER NOT NULL DEFAULT 0,
           event_observed INTEGER NOT NULL DEFAULT 0,
           sample_rank INTEGER NOT NULL,
           PRIMARY KEY(forecast_id, horizon_seconds, side, normalized_distance)
         );
         CREATE INDEX IF NOT EXISTS barrier_examples_bucket_idx
           ON barrier_examples(horizon_seconds, side, normalized_distance);
         CREATE TABLE IF NOT EXISTS barrier_skill (
           horizon_seconds INTEGER NOT NULL,
           side TEXT NOT NULL,
           normalized_distance REAL NOT NULL,
           sample_count INTEGER NOT NULL,
           modeled_touch_probability REAL NOT NULL,
           realized_touch_rate REAL NOT NULL,
           mean_brier REAL NOT NULL,
           PRIMARY KEY(horizon_seconds, side, normalized_distance)
         );
         CREATE TABLE IF NOT EXISTS compatibility_examples (
           compatibility_id TEXT PRIMARY KEY,
           forecast_id TEXT NOT NULL,
           horizon_seconds INTEGER NOT NULL,
           trading_date TEXT NOT NULL,
           symbol TEXT NOT NULL,
           candidate_id TEXT NOT NULL,
           structure_kind TEXT NOT NULL,
           objective TEXT NOT NULL,
           disposition TEXT NOT NULL,
           gate_mode TEXT NOT NULL,
           source_price REAL NOT NULL,
           barrier_side TEXT,
           barrier_price REAL,
           normalized_distance REAL,
           raw_probability_touch REAL,
           probability_touch REAL,
           confidence_lower REAL,
           confidence_upper REAL,
           modeled_expected_pnl REAL,
           realized_touched INTEGER,
           remote_barrier_reached INTEGER,
           rejected_positive_modeled_ev INTEGER NOT NULL,
           hierarchy_score REAL,
           estimated_compute_saved_micros INTEGER NOT NULL DEFAULT 0,
           sample_rank INTEGER NOT NULL,
           evidence_payload_zstd BLOB NOT NULL
         );
         CREATE INDEX IF NOT EXISTS compatibility_examples_date_idx
           ON compatibility_examples(trading_date, structure_kind, disposition);
         CREATE TABLE IF NOT EXISTS counterfactual_trade_examples (
           counterfactual_id TEXT PRIMARY KEY,
           compatibility_id TEXT NOT NULL,
           trading_date TEXT NOT NULL,
           symbol TEXT NOT NULL,
           structure TEXT NOT NULL,
           prediction_id TEXT NOT NULL,
           candidate_id TEXT NOT NULL,
           result TEXT NOT NULL,
           pnl_micros INTEGER NOT NULL,
           return_on_defined_risk REAL NOT NULL,
           exit_trigger TEXT,
           maximum_loss_micros INTEGER NOT NULL,
           campaign_id TEXT NOT NULL DEFAULT '',
           eligible_rejected_count INTEGER NOT NULL DEFAULT 0,
           eligible_stratum_count INTEGER NOT NULL DEFAULT 0,
           sampled_count INTEGER NOT NULL DEFAULT 0,
           inclusion_probability REAL,
           sampling_policy_version TEXT NOT NULL DEFAULT '',
           sampling_hash TEXT NOT NULL DEFAULT '',
           structure_family TEXT NOT NULL DEFAULT '',
           barrier_distance_bucket TEXT NOT NULL DEFAULT '',
           objective TEXT NOT NULL DEFAULT '',
           lane TEXT NOT NULL DEFAULT 'COMPATIBILITY',
           modeled_expected_pnl_micros REAL,
           stressed_expected_pnl_micros REAL,
           entry_expected_return_on_risk REAL,
           liquidity_score REAL,
           fill_uncertainty_micros INTEGER,
           horizon_seconds INTEGER,
           regime TEXT NOT NULL DEFAULT '',
           sample_rank INTEGER NOT NULL,
           evidence_payload_zstd BLOB NOT NULL
         );
         CREATE INDEX IF NOT EXISTS counterfactual_trade_compatibility_idx
           ON counterfactual_trade_examples(compatibility_id, trading_date);
         CREATE TABLE IF NOT EXISTS compatibility_skill (
           structure_kind TEXT NOT NULL,
           objective TEXT NOT NULL,
           sample_count INTEGER NOT NULL,
           rejected_count INTEGER NOT NULL,
           matured_rejected_count INTEGER NOT NULL,
           remote_barrier_reached_count INTEGER NOT NULL,
           rejected_positive_modeled_ev_count INTEGER NOT NULL,
           estimated_evaluations_saved INTEGER NOT NULL,
           PRIMARY KEY(structure_kind, objective)
         );
         CREATE TABLE IF NOT EXISTS skill_matrix_v4 (
           model_id TEXT NOT NULL,
           hierarchy_level TEXT NOT NULL,
           horizon_seconds INTEGER NOT NULL DEFAULT 0,
           regime TEXT NOT NULL DEFAULT '',
           side TEXT NOT NULL DEFAULT '',
           distance_label TEXT NOT NULL DEFAULT '',
           session_phase TEXT NOT NULL DEFAULT '',
           sample_count INTEGER NOT NULL,
           unique_days INTEGER NOT NULL,
           mean_brier REAL NOT NULL,
           mean_log_loss REAL NOT NULL,
           calibration_error REAL NOT NULL,
           touch_time_mae_seconds REAL,
           best_incumbent_model_id TEXT NOT NULL,
           brier_skill_vs_best_incumbent REAL,
           brier_delta_vs_best_ci95_lower REAL,
           brier_delta_vs_best_ci95_upper REAL,
           status TEXT NOT NULL,
           PRIMARY KEY(
             model_id, hierarchy_level, horizon_seconds, regime, side,
             distance_label, session_phase
           )
         );
         CREATE TABLE IF NOT EXISTS residual_correlation_v4 (
           model_id_left TEXT NOT NULL,
           model_id_right TEXT NOT NULL,
           sample_count INTEGER NOT NULL,
           unique_days INTEGER NOT NULL,
           residual_correlation REAL NOT NULL,
           PRIMARY KEY(model_id_left, model_id_right)
         );
         CREATE TABLE IF NOT EXISTS model_forecast_examples (
           parent_forecast_id TEXT NOT NULL,
           model_id TEXT NOT NULL,
           horizon_seconds INTEGER NOT NULL,
           trading_date TEXT NOT NULL,
           symbol TEXT NOT NULL,
           decision_timestamp TEXT NOT NULL,
           model_status TEXT NOT NULL,
           probability_touch REAL,
           probability_target_first REAL,
           predicted_iv_change_points REAL,
           predicted_skew_change REAL,
           sample_rank INTEGER NOT NULL,
           payload_zstd BLOB NOT NULL,
           PRIMARY KEY(parent_forecast_id, model_id, horizon_seconds)
         );
         CREATE INDEX IF NOT EXISTS model_forecast_examples_date_idx
           ON model_forecast_examples(trading_date, model_id, horizon_seconds);",
    )?;
    let mut schema: String = connection.query_row(
        "SELECT value FROM metadata WHERE key='schema_version'",
        [],
        |row| row.get(0),
    )?;
    if schema == "1" {
        add_column_if_missing(
            connection,
            "barrier_examples",
            "trading_date",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        add_column_if_missing(
            connection,
            "barrier_examples",
            "feature_cutoff_timestamp",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        add_column_if_missing(
            connection,
            "barrier_examples",
            "censor_seconds",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
        add_column_if_missing(
            connection,
            "barrier_examples",
            "event_observed",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
        add_column_if_missing(
            connection,
            "barrier_examples",
            "modeled_touch_time_p50_seconds",
            "REAL",
        )?;
        connection.execute_batch(
            "UPDATE barrier_examples SET censor_seconds=horizon_seconds,
               event_observed=touched WHERE censor_seconds=0;
             UPDATE metadata SET value='2' WHERE key='schema_version';",
        )?;
        "2".clone_into(&mut schema);
    }
    if schema == "2" {
        for (column, definition) in [
            ("challenger_probability_touch", "REAL"),
            ("challenger_touch_time_p50_seconds", "REAL"),
            ("challenger_authority", "TEXT"),
            ("challenger_model_version", "TEXT"),
        ] {
            add_column_if_missing(connection, "barrier_examples", column, definition)?;
        }
        add_column_if_missing(
            connection,
            "compatibility_examples",
            "hierarchy_score",
            "REAL",
        )?;
        add_column_if_missing(
            connection,
            "compatibility_examples",
            "estimated_compute_saved_micros",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
        connection.execute(
            "UPDATE metadata SET value='3' WHERE key='schema_version'",
            [],
        )?;
        "3".clone_into(&mut schema);
    }
    if schema == "3" {
        connection.execute(
            "UPDATE metadata SET value='4' WHERE key='schema_version'",
            [],
        )?;
        "4".clone_into(&mut schema);
    }
    if schema == "4" {
        for (column, definition) in [
            ("campaign_id", "TEXT NOT NULL DEFAULT ''"),
            ("eligible_rejected_count", "INTEGER NOT NULL DEFAULT 0"),
            ("eligible_stratum_count", "INTEGER NOT NULL DEFAULT 0"),
            ("sampled_count", "INTEGER NOT NULL DEFAULT 0"),
            ("inclusion_probability", "REAL"),
            ("sampling_policy_version", "TEXT NOT NULL DEFAULT ''"),
            ("sampling_hash", "TEXT NOT NULL DEFAULT ''"),
            ("structure_family", "TEXT NOT NULL DEFAULT ''"),
            ("barrier_distance_bucket", "TEXT NOT NULL DEFAULT ''"),
            ("objective", "TEXT NOT NULL DEFAULT ''"),
        ] {
            add_column_if_missing(
                connection,
                "counterfactual_trade_examples",
                column,
                definition,
            )?;
        }
        connection.execute(
            "UPDATE metadata SET value='5' WHERE key='schema_version'",
            [],
        )?;
        "5".clone_into(&mut schema);
    }
    if schema == "5" {
        for (column, definition) in [
            ("conditional_probability_touch", "REAL"),
            ("conditional_model_version", "TEXT"),
            ("routed_probability_touch", "REAL"),
            ("router_version", "TEXT"),
        ] {
            add_column_if_missing(connection, "barrier_examples", column, definition)?;
        }
        connection.execute(
            "UPDATE metadata SET value='6' WHERE key='schema_version'",
            [],
        )?;
        "6".clone_into(&mut schema);
    }
    if schema == "6" {
        for (column, definition) in [
            ("source_atm_iv", "REAL"),
            ("outcome_atm_iv", "REAL"),
            ("realized_iv_change_points", "REAL"),
            ("realized_skew_change", "REAL"),
        ] {
            add_column_if_missing(connection, "forecast_examples", column, definition)?;
        }
        connection.execute(
            "UPDATE metadata SET value='7' WHERE key='schema_version'",
            [],
        )?;
        "7".clone_into(&mut schema);
    }
    if schema == "7" {
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS skill_matrix_v4 (
               model_id TEXT NOT NULL,
               hierarchy_level TEXT NOT NULL,
               horizon_seconds INTEGER NOT NULL DEFAULT 0,
               regime TEXT NOT NULL DEFAULT '',
               side TEXT NOT NULL DEFAULT '',
               distance_label TEXT NOT NULL DEFAULT '',
               session_phase TEXT NOT NULL DEFAULT '',
               sample_count INTEGER NOT NULL,
               unique_days INTEGER NOT NULL,
               mean_brier REAL NOT NULL,
               mean_log_loss REAL NOT NULL,
               calibration_error REAL NOT NULL,
               touch_time_mae_seconds REAL,
               best_incumbent_model_id TEXT NOT NULL,
               brier_skill_vs_best_incumbent REAL,
               brier_delta_vs_best_ci95_lower REAL,
               brier_delta_vs_best_ci95_upper REAL,
               status TEXT NOT NULL,
               PRIMARY KEY(
                 model_id, hierarchy_level, horizon_seconds, regime, side,
                 distance_label, session_phase
               )
             );
             CREATE TABLE IF NOT EXISTS residual_correlation_v4 (
               model_id_left TEXT NOT NULL,
               model_id_right TEXT NOT NULL,
               sample_count INTEGER NOT NULL,
               unique_days INTEGER NOT NULL,
               residual_correlation REAL NOT NULL,
               PRIMARY KEY(model_id_left, model_id_right)
             );
             UPDATE metadata SET value='8' WHERE key='schema_version';",
        )?;
        "8".clone_into(&mut schema);
    }
    if schema == "8" {
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS model_forecast_examples (
               parent_forecast_id TEXT NOT NULL,
               model_id TEXT NOT NULL,
               horizon_seconds INTEGER NOT NULL,
               trading_date TEXT NOT NULL,
               symbol TEXT NOT NULL,
               decision_timestamp TEXT NOT NULL,
               model_status TEXT NOT NULL,
               probability_touch REAL,
               probability_target_first REAL,
               predicted_iv_change_points REAL,
               predicted_skew_change REAL,
               sample_rank INTEGER NOT NULL,
               payload_zstd BLOB NOT NULL,
               PRIMARY KEY(parent_forecast_id, model_id, horizon_seconds)
             );
             CREATE INDEX IF NOT EXISTS model_forecast_examples_date_idx
               ON model_forecast_examples(trading_date, model_id, horizon_seconds);
             UPDATE metadata SET value='9' WHERE key='schema_version';",
        )?;
        "9".clone_into(&mut schema);
    }
    if schema == "9" {
        for (column, definition) in [
            ("lane", "TEXT NOT NULL DEFAULT 'COMPATIBILITY'"),
            ("modeled_expected_pnl_micros", "REAL"),
            ("stressed_expected_pnl_micros", "REAL"),
            ("entry_expected_return_on_risk", "REAL"),
            ("liquidity_score", "REAL"),
            ("fill_uncertainty_micros", "INTEGER"),
            ("horizon_seconds", "INTEGER"),
            ("regime", "TEXT NOT NULL DEFAULT ''"),
        ] {
            add_column_if_missing(
                connection,
                "counterfactual_trade_examples",
                column,
                definition,
            )?;
        }
        connection.execute(
            "UPDATE metadata SET value='10' WHERE key='schema_version'",
            [],
        )?;
        "10".clone_into(&mut schema);
    }
    if schema == "10" {
        connection.execute_batch(
            "CREATE TABLE counterfactual_trade_examples_v11 (
               counterfactual_id TEXT PRIMARY KEY,
               compatibility_id TEXT NOT NULL,
               trading_date TEXT NOT NULL,
               symbol TEXT NOT NULL,
               structure TEXT NOT NULL,
               prediction_id TEXT NOT NULL,
               candidate_id TEXT NOT NULL,
               result TEXT NOT NULL,
               pnl_micros INTEGER NOT NULL,
               return_on_defined_risk REAL NOT NULL,
               exit_trigger TEXT,
               maximum_loss_micros INTEGER NOT NULL,
               campaign_id TEXT NOT NULL DEFAULT '',
               eligible_rejected_count INTEGER NOT NULL DEFAULT 0,
               eligible_stratum_count INTEGER NOT NULL DEFAULT 0,
               sampled_count INTEGER NOT NULL DEFAULT 0,
               inclusion_probability REAL,
               sampling_policy_version TEXT NOT NULL DEFAULT '',
               sampling_hash TEXT NOT NULL DEFAULT '',
               structure_family TEXT NOT NULL DEFAULT '',
               barrier_distance_bucket TEXT NOT NULL DEFAULT '',
               objective TEXT NOT NULL DEFAULT '',
               lane TEXT NOT NULL DEFAULT 'COMPATIBILITY',
               modeled_expected_pnl_micros REAL,
               stressed_expected_pnl_micros REAL,
               entry_expected_return_on_risk REAL,
               liquidity_score REAL,
               fill_uncertainty_micros INTEGER,
               horizon_seconds INTEGER,
               regime TEXT NOT NULL DEFAULT '',
               sample_rank INTEGER NOT NULL,
               evidence_payload_zstd BLOB NOT NULL
             );
             INSERT INTO counterfactual_trade_examples_v11(
               counterfactual_id,compatibility_id,trading_date,symbol,structure,
               prediction_id,candidate_id,result,pnl_micros,return_on_defined_risk,
               exit_trigger,maximum_loss_micros,campaign_id,eligible_rejected_count,
               eligible_stratum_count,sampled_count,inclusion_probability,
               sampling_policy_version,sampling_hash,structure_family,
               barrier_distance_bucket,objective,lane,modeled_expected_pnl_micros,
               stressed_expected_pnl_micros,entry_expected_return_on_risk,
               liquidity_score,fill_uncertainty_micros,horizon_seconds,regime,
               sample_rank,evidence_payload_zstd
             )
             SELECT counterfactual_id,compatibility_id,trading_date,symbol,structure,
               prediction_id,candidate_id,result,pnl_micros,return_on_defined_risk,
               exit_trigger,maximum_loss_micros,campaign_id,eligible_rejected_count,
               eligible_stratum_count,sampled_count,inclusion_probability,
               sampling_policy_version,sampling_hash,structure_family,
               barrier_distance_bucket,objective,lane,modeled_expected_pnl_micros,
               stressed_expected_pnl_micros,entry_expected_return_on_risk,
               liquidity_score,fill_uncertainty_micros,horizon_seconds,regime,
               sample_rank,evidence_payload_zstd
             FROM counterfactual_trade_examples;
             DROP TABLE counterfactual_trade_examples;
             ALTER TABLE counterfactual_trade_examples_v11 RENAME TO counterfactual_trade_examples;
             CREATE INDEX counterfactual_trade_compatibility_idx
               ON counterfactual_trade_examples(compatibility_id, trading_date);
             UPDATE metadata SET value='11' WHERE key='schema_version';",
        )?;
        "11".clone_into(&mut schema);
    }
    if schema != LEARNING_SCHEMA_VERSION.to_string() {
        bail!("learning database schema {schema} is unsupported")
    }
    Ok(())
}

fn add_column_if_missing(
    connection: &Connection,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<()> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !columns.iter().any(|existing| existing == column) {
        connection.execute_batch(&format!(
            "ALTER TABLE {table} ADD COLUMN {column} {definition}"
        ))?;
    }
    Ok(())
}

fn import_forecasts(connection: &Connection, path: &Path, trading_date: &str) -> Result<u64> {
    let mut reader = JournalReader::open(path)?;
    let mut count = 0_u64;
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if event.event_type != "TASTYCAST_FORECAST" {
            continue;
        }
        let payload = &event.payload;
        let forecast_id = required_string(payload, "forecastId")?;
        let symbol = required_string(payload, "symbol")?;
        let decision_timestamp = required_string(payload, "decisionTimestamp")?;
        let ensemble_version = required_string(payload, "ensembleVersion")?;
        let regime = required_string(payload, "regime")?;
        let quality = required_string(payload, "quality")?;
        let config_hash = required_string(payload, "configHash")?;
        let horizons = payload
            .get("horizons")
            .and_then(Value::as_array)
            .context("forecast has no horizons")?;
        for horizon in horizons {
            let horizon_seconds = required_i64(horizon, "horizonSeconds")?;
            let learning_payload = json!({
                "forecastId": forecast_id,
                "symbol": symbol,
                "decisionTimestamp": decision_timestamp,
                "sourceSnapshotId": payload.get("sourceSnapshotId"),
                "sourcePriceTimestamp": payload.get("sourcePriceTimestamp"),
                "sourcePrice": payload.get("sourcePrice"),
                "sourceSampleCount": payload.get("sourceSampleCount"),
                "sourceAgeMs": payload.get("sourceAgeMs"),
                "regime": regime,
                "regimeConfidence": payload.get("regimeConfidence"),
                "quality": quality,
                "qualityReason": payload.get("qualityReason"),
                "ensembleVersion": ensemble_version,
                "weightPolicyVersion": payload.get("weightPolicyVersion"),
                "calibrationVersion": payload.get("calibrationVersion"),
                "calibrationSnapshotId": payload.get("calibrationSnapshotId"),
                "crossMarketContext": payload.get("crossMarketContext"),
                "marketState": payload.get("marketState"),
                "uncertaintyState": payload.get("uncertaintyState"),
                "competingRisks": payload.get("competingRisks"),
                "jointPriceIv": payload.get("jointPriceIv"),
                "pathChallengers": payload.get("pathChallengers"),
                "barrierSurface": payload.get("barrierSurface"),
                "configHash": config_hash,
                "horizon": horizon,
            });
            let payload_bytes = zstd_json(&learning_payload)?;
            connection.execute(
                "INSERT INTO forecast_examples(
                   forecast_id,horizon_seconds,session_id,trading_date,symbol,
                   decision_timestamp,ensemble_version,config_hash,regime,quality,
                   probability_up,expected_return,direction_agreement,forecast_dispersion,
                   sample_rank,forecast_payload_zstd
                 ) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(forecast_id,horizon_seconds) DO UPDATE SET
                   session_id=excluded.session_id,
                   trading_date=excluded.trading_date,
                   symbol=excluded.symbol,
                   decision_timestamp=excluded.decision_timestamp,
                   ensemble_version=excluded.ensemble_version,
                   config_hash=excluded.config_hash,
                   regime=excluded.regime,
                   quality=excluded.quality,
                   probability_up=excluded.probability_up,
                   expected_return=excluded.expected_return,
                   direction_agreement=excluded.direction_agreement,
                   forecast_dispersion=excluded.forecast_dispersion,
                   forecast_payload_zstd=excluded.forecast_payload_zstd",
                params![
                    forecast_id,
                    horizon_seconds,
                    event.session_id.to_string(),
                    trading_date,
                    symbol,
                    decision_timestamp,
                    ensemble_version,
                    config_hash,
                    regime,
                    quality,
                    required_f64(horizon, "probabilityUp")?,
                    required_f64(horizon, "expectedReturn")?,
                    required_f64(horizon, "directionAgreement")?,
                    required_f64(horizon, "forecastDispersion")?,
                    sample_rank(&format!("{forecast_id}/{horizon_seconds}")),
                    payload_bytes,
                ],
            )?;
            count = count.saturating_add(1);
        }
    }
    Ok(count)
}

fn import_model_forecasts(connection: &Connection, path: &Path, trading_date: &str) -> Result<u64> {
    let mut reader = JournalReader::open(path)?;
    let mut count = 0_u64;
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if event.event_type != "TASTYCAST_MODEL_FORECAST" {
            continue;
        }
        let payload = &event.payload;
        let parent_forecast_id = required_string(payload, "parentForecastId")?;
        let symbol = required_string(payload, "symbol")?;
        let decision_timestamp = required_string(payload, "decisionTimestamp")?;
        let forecasts = payload
            .get("forecasts")
            .and_then(Value::as_array)
            .context("model forecast set has no forecasts")?;
        for forecast in forecasts {
            let identity = forecast
                .get("identity")
                .context("model forecast has no identity")?;
            let context = forecast
                .get("context")
                .context("model forecast has no context")?;
            let model_id = required_string(identity, "modelId")?;
            let horizon_seconds = required_i64(context, "horizonSeconds")?;
            let model_status = forecast
                .get("uncertainty")
                .and_then(|value| value.get("modelStatus"))
                .and_then(Value::as_str)
                .unwrap_or("UNAVAILABLE");
            if model_status != "AVAILABLE" {
                continue;
            }
            let raw = forecast.get("raw").unwrap_or(forecast);
            connection.execute(
                "INSERT INTO model_forecast_examples(
                   parent_forecast_id,model_id,horizon_seconds,trading_date,symbol,
                   decision_timestamp,model_status,probability_touch,probability_target_first,
                   predicted_iv_change_points,predicted_skew_change,sample_rank,payload_zstd
                 ) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(parent_forecast_id,model_id,horizon_seconds) DO UPDATE SET
                   trading_date=excluded.trading_date,
                   symbol=excluded.symbol,
                   decision_timestamp=excluded.decision_timestamp,
                   model_status=excluded.model_status,
                   probability_touch=excluded.probability_touch,
                   probability_target_first=excluded.probability_target_first,
                   predicted_iv_change_points=excluded.predicted_iv_change_points,
                   predicted_skew_change=excluded.predicted_skew_change,
                   payload_zstd=excluded.payload_zstd",
                params![
                    parent_forecast_id,
                    model_id,
                    horizon_seconds,
                    trading_date,
                    symbol,
                    decision_timestamp,
                    model_status,
                    barrier_touch_probability(raw),
                    competing_risk_target_probability(raw),
                    nested_optional_f64(raw.get("ivForecast"), "atmIvChange")?,
                    nested_optional_f64(raw.get("ivForecast"), "skewChange")?,
                    sample_rank(&format!(
                        "{parent_forecast_id}/{model_id}/{horizon_seconds}"
                    )),
                    zstd_json(forecast)?,
                ],
            )?;
            count = count.saturating_add(1);
        }
    }
    Ok(count)
}

fn barrier_touch_probability(raw: &Value) -> Option<f64> {
    raw.get("barrierSurface")
        .and_then(|surface| surface.get("points"))
        .and_then(Value::as_array)
        .and_then(|points| {
            points.iter().find(|point| {
                point.get("side").and_then(Value::as_str) == Some("UPSIDE")
                    && point
                        .get("normalizedDistance")
                        .and_then(Value::as_f64)
                        .is_some_and(|distance| (distance - 1.0).abs() <= 1e-9)
            })
        })
        .and_then(|point| point.get("probabilityTouch"))
        .and_then(Value::as_f64)
}

fn competing_risk_target_probability(raw: &Value) -> Option<f64> {
    raw.get("competingRisk")
        .and_then(|value| value.get("targetFirst"))
        .and_then(Value::as_f64)
}

fn import_outcomes(connection: &Connection, path: &Path) -> Result<(u64, u64)> {
    let mut reader = JournalReader::open(path)?;
    let mut count = 0_u64;
    let mut unmatched = 0_u64;
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if event.event_type != "TASTYCAST_FORECAST_OUTCOME" {
            continue;
        }
        let payload = &event.payload;
        let forecast_id = required_string(payload, "forecastId")?;
        let horizon_seconds = required_i64(payload, "horizonSeconds")?;
        let path_value = payload.get("path");
        let score = payload.get("score").context("outcome has no score")?;
        let updated = connection.execute(
            "UPDATE forecast_examples SET
               outcome_timestamp=?,realized_return=?,maximum_favorable_excursion=?,
               maximum_adverse_excursion=?,realized_path_volatility=?,brier_score=?,
               log_loss=?,mean_quantile_loss=?,approximate_crps=?,p10_p90_covered=?,
               p25_p75_covered=?,source_atm_iv=?,outcome_atm_iv=?,
               realized_iv_change_points=?,realized_skew_change=?,outcome_payload_zstd=?
             WHERE forecast_id=? AND horizon_seconds=?",
            params![
                required_string(payload, "outcomeTimestamp")?,
                required_f64(payload, "realizedReturn")?,
                nested_optional_f64(path_value, "maximumFavorableExcursion")?,
                nested_optional_f64(path_value, "maximumAdverseExcursion")?,
                nested_optional_f64(path_value, "realizedPathVolatility")?,
                required_f64(score, "brierScore")?,
                required_f64(score, "logLoss")?,
                required_f64(score, "meanQuantileLoss")?,
                required_f64(score, "approximateCrps")?,
                bool_i64(score, "p10P90Covered")?,
                bool_i64(score, "p25P75Covered")?,
                optional_f64(payload, "sourceAtmIv")?,
                optional_f64(payload, "outcomeAtmIv")?,
                optional_f64(payload, "realizedIvChangePoints")?,
                optional_f64(payload, "realizedSkewChange")?,
                zstd_json(payload)?,
                forecast_id,
                horizon_seconds,
            ],
        )?;
        if updated == 0 {
            unmatched = unmatched.saturating_add(1);
        } else {
            let compressed: Vec<u8> = connection.query_row(
                "SELECT forecast_payload_zstd FROM forecast_examples
                 WHERE forecast_id=?1 AND horizon_seconds=?2",
                params![forecast_id, horizon_seconds],
                |row| row.get(0),
            )?;
            let forecast: Value =
                serde_json::from_slice(&zstd::stream::decode_all(compressed.as_slice())?)?;
            let horizon = forecast
                .get("horizon")
                .context("compact forecast has no horizon")?;
            let served = horizon
                .get("returnQuantiles")
                .context("compact forecast has no served return quantiles")?;
            let raw = horizon
                .get("rawReturnQuantiles")
                .filter(|value| !value.is_null())
                .unwrap_or(served);
            connection.execute(
                "INSERT INTO calibration_observations(
                   forecast_id,horizon_seconds,outcome_timestamp,raw_quantiles_json,
                   served_quantiles_json,realized_return
                 ) VALUES(?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(forecast_id,horizon_seconds) DO UPDATE SET
                   outcome_timestamp=excluded.outcome_timestamp,
                   raw_quantiles_json=excluded.raw_quantiles_json,
                   served_quantiles_json=excluded.served_quantiles_json,
                   realized_return=excluded.realized_return",
                params![
                    forecast_id,
                    horizon_seconds,
                    required_string(payload, "outcomeTimestamp")?,
                    serde_json::to_string(raw)?,
                    serde_json::to_string(served)?,
                    required_f64(payload, "realizedReturn")?,
                ],
            )?;
            import_barrier_outcomes(connection, forecast_id, horizon_seconds, &forecast, payload)?;
        }
        count = count.saturating_add(1);
    }
    Ok((count, unmatched))
}

#[allow(clippy::too_many_lines)]
fn import_barrier_outcomes(
    connection: &Connection,
    forecast_id: &str,
    horizon_seconds: i64,
    forecast: &Value,
    outcome: &Value,
) -> Result<()> {
    let (trading_date, feature_cutoff_timestamp): (String, String) = connection.query_row(
        "SELECT trading_date,decision_timestamp FROM forecast_examples
         WHERE forecast_id=?1 AND horizon_seconds=?2",
        params![forecast_id, horizon_seconds],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let Some(surface_barriers) = forecast
        .get("barrierSurface")
        .and_then(|surface| surface.get("barriers"))
        .and_then(Value::as_array)
    else {
        return Ok(());
    };
    let Some(outcomes) = outcome
        .get("path")
        .and_then(|path| path.get("barrierOutcomes"))
        .and_then(Value::as_array)
    else {
        return Ok(());
    };
    for actual in outcomes {
        let side = required_string(actual, "side")?;
        let distance = required_f64(actual, "normalizedDistance")?;
        let Some(modeled) = surface_barriers.iter().find(|barrier| {
            barrier.get("side").and_then(Value::as_str) == Some(side)
                && barrier
                    .get("normalizedDistance")
                    .and_then(Value::as_f64)
                    .is_some_and(|value| (value - distance).abs() <= 1e-9)
        }) else {
            bail!("barrier outcome has no matching immutable forecast barrier")
        };
        let probability = modeled
            .get("probabilities")
            .and_then(Value::as_array)
            .and_then(|probabilities| {
                probabilities.iter().find(|candidate| {
                    candidate.get("horizonSeconds").and_then(Value::as_i64) == Some(horizon_seconds)
                })
            })
            .context("barrier forecast has no matching horizon probability")?;
        let probability_touch = required_f64(probability, "probabilityTouch")?;
        let challenger = modeled.get("challenger").filter(|value| !value.is_null());
        let challenger_probability_touch = challenger
            .and_then(|value| value.get("probabilities"))
            .and_then(Value::as_array)
            .and_then(|probabilities| {
                probabilities.iter().find(|candidate| {
                    candidate.get("horizonSeconds").and_then(Value::as_i64) == Some(horizon_seconds)
                })
            })
            .and_then(|value| value.get("probabilityTouch"))
            .and_then(Value::as_f64);
        let conditional = modeled
            .get("conditionalChallenger")
            .filter(|value| !value.is_null());
        let conditional_probability_touch = conditional
            .and_then(|value| value.get("probabilities"))
            .and_then(Value::as_array)
            .and_then(|probabilities| {
                probabilities.iter().find(|candidate| {
                    candidate.get("horizonSeconds").and_then(Value::as_i64) == Some(horizon_seconds)
                })
            })
            .and_then(|value| value.get("probabilityTouch"))
            .and_then(Value::as_f64);
        let routed = modeled
            .get("routedChallenger")
            .filter(|value| !value.is_null());
        let routed_probability_touch = routed
            .and_then(|value| value.get("probabilities"))
            .and_then(Value::as_array)
            .and_then(|probabilities| {
                probabilities.iter().find(|candidate| {
                    candidate.get("horizonSeconds").and_then(Value::as_i64) == Some(horizon_seconds)
                })
            })
            .and_then(|value| value.get("probabilityTouch"))
            .and_then(Value::as_f64);
        let touched = actual
            .get("touched")
            .and_then(Value::as_bool)
            .context("barrier outcome has no touched label")?;
        let observed = if touched { 1.0 } else { 0.0 };
        let identity = format!("{forecast_id}/{horizon_seconds}/{side}/{distance:.6}");
        connection.execute(
            "INSERT INTO barrier_examples(
               forecast_id,horizon_seconds,side,normalized_distance,barrier_price,
               probability_touch,probability_terminal_cross,touched,first_touch_seconds,
               modeled_touch_time_p50_seconds,challenger_probability_touch,
               challenger_touch_time_p50_seconds,challenger_authority,challenger_model_version,
               conditional_probability_touch,conditional_model_version,
               routed_probability_touch,router_version,
               brier_score,trading_date,feature_cutoff_timestamp,censor_seconds,event_observed,
               sample_rank
             ) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT(forecast_id,horizon_seconds,side,normalized_distance) DO UPDATE SET
               barrier_price=excluded.barrier_price,
               probability_touch=excluded.probability_touch,
               probability_terminal_cross=excluded.probability_terminal_cross,
               touched=excluded.touched,
               first_touch_seconds=excluded.first_touch_seconds,
               modeled_touch_time_p50_seconds=excluded.modeled_touch_time_p50_seconds,
               challenger_probability_touch=excluded.challenger_probability_touch,
               challenger_touch_time_p50_seconds=excluded.challenger_touch_time_p50_seconds,
               challenger_authority=excluded.challenger_authority,
               challenger_model_version=excluded.challenger_model_version,
               conditional_probability_touch=excluded.conditional_probability_touch,
               conditional_model_version=excluded.conditional_model_version,
               routed_probability_touch=excluded.routed_probability_touch,
               router_version=excluded.router_version,
               brier_score=excluded.brier_score,
               trading_date=excluded.trading_date,
               feature_cutoff_timestamp=excluded.feature_cutoff_timestamp,
               censor_seconds=excluded.censor_seconds,
               event_observed=excluded.event_observed",
            params![
                forecast_id,
                horizon_seconds,
                side,
                distance,
                required_f64(actual, "price")?,
                probability_touch,
                required_f64(probability, "probabilityTerminalCross")?,
                i64::from(touched),
                optional_f64(actual, "firstTouchSeconds")?,
                optional_f64(modeled, "touchTimeP50Seconds")?,
                challenger_probability_touch,
                challenger
                    .and_then(|value| value.get("touchTimeP50Seconds"))
                    .and_then(Value::as_f64),
                challenger
                    .and_then(|value| value.get("authority"))
                    .and_then(Value::as_str),
                challenger
                    .and_then(|value| value.get("modelVersion"))
                    .and_then(Value::as_str),
                conditional_probability_touch,
                conditional
                    .and_then(|value| value.get("modelVersion"))
                    .and_then(Value::as_str),
                routed_probability_touch,
                routed
                    .and_then(|value| value.get("routerVersion"))
                    .and_then(Value::as_str),
                (probability_touch - observed).powi(2),
                trading_date,
                feature_cutoff_timestamp,
                horizon_seconds,
                i64::from(touched),
                sample_rank(&identity),
            ],
        )?;
    }
    Ok(())
}

fn import_trades(connection: &Connection, path: &Path) -> Result<BTreeSet<String>> {
    validate_input(path)?;
    let root: Value = serde_json::from_slice(&fs::read(path)?)?;
    let trades = root
        .get("trades")
        .and_then(Value::as_array)
        .context("trade ledger has no trades array")?;
    let mut imported = BTreeSet::new();
    for trade in trades {
        if required_string(trade, "status")? != "CLOSED" {
            continue;
        }
        let trade_id = required_string(trade, "trade_id")?;
        connection.execute(
            "INSERT INTO trade_examples(
               trade_id,trading_date,symbol,structure,prediction_id,candidate_id,result,
               pnl_micros,return_on_defined_risk,sample_rank,trade_payload_zstd
             ) VALUES(?,?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT(trade_id) DO UPDATE SET
               trading_date=excluded.trading_date,symbol=excluded.symbol,
               structure=excluded.structure,prediction_id=excluded.prediction_id,
               candidate_id=excluded.candidate_id,result=excluded.result,
               pnl_micros=excluded.pnl_micros,
               return_on_defined_risk=excluded.return_on_defined_risk,
               trade_payload_zstd=excluded.trade_payload_zstd",
            params![
                trade_id,
                required_string(trade, "trading_date")?,
                required_string(trade, "symbol")?,
                required_string(trade, "structure")?,
                required_string(trade, "prediction_id")?,
                required_string(trade, "candidate_id")?,
                required_string(trade, "result")?,
                required_i64(trade, "pnl_micros")?,
                optional_f64(trade, "return_on_defined_risk")?,
                sample_rank(trade_id),
                zstd_json(trade)?,
            ],
        )?;
        imported.insert(trade_id.to_owned());
    }
    Ok(imported)
}

#[allow(clippy::too_many_lines)]
fn load_trade_learning_episodes(connection: &Connection) -> Result<Vec<TradeLearningEpisode>> {
    let mut statement = connection.prepare(
        "SELECT trade_id,trading_date,symbol,structure,result,pnl_micros,
                return_on_defined_risk,trade_payload_zstd
           FROM trade_examples
          ORDER BY trading_date,trade_id",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, Option<f64>>(6)?,
                row.get::<_, Vec<u8>>(7)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(
            |(
                trade_id,
                trading_date,
                symbol,
                structure,
                result,
                pnl_micros,
                return_on_risk,
                blob,
            )| {
                let decoded = zstd::stream::decode_all(Cursor::new(blob))?;
                let payload: Value = serde_json::from_slice(&decoded)
                    .with_context(|| format!("trade {trade_id} has invalid compressed payload"))?;
                let opened_at =
                    payload_timestamp(&payload, &[&["opened_at"], &["position", "opened_at"]])
                        .with_context(|| format!("trade {trade_id} has no opened_at"))?;
                let closed_at =
                    payload_timestamp(&payload, &[&["closed_at"], &["decision", "decided_at"]])
                        .with_context(|| format!("trade {trade_id} has no closed_at"))?;
                let maximum_loss_micros = payload_i64(
                    &payload,
                    &[
                        &["maximum_loss_micros"],
                        &["position", "maximum_loss_micros"],
                    ],
                );
                let exit_mark_age_ms = payload_i64(
                    &payload,
                    &[&["exit_mark_age_ms"], &["decision", "mark_age_ms"]],
                );
                let source_lag_ms = payload_i64(&payload, &[&["source_lag_ms"]]).or_else(|| {
                    let source = payload_timestamp(&payload, &[&["mark", "source_timestamp"]])?;
                    Some((closed_at - source).num_milliseconds().max(0))
                });
                let duration_seconds = payload_i64(&payload, &[&["duration_seconds"]])
                    .or_else(|| Some((closed_at - opened_at).num_seconds().max(0)));
                let date = NaiveDate::parse_from_str(&trading_date, "%Y-%m-%d")
                    .with_context(|| format!("trade {trade_id} has invalid trading date"))?;
                Ok(TradeLearningEpisode {
                    episode_id: trade_id.clone(),
                    trade_id,
                    episode_class: "EXECUTED_TRADE".to_owned(),
                    trading_date: date,
                    symbol,
                    structure: normalize_structure_label(&structure),
                    opened_at,
                    closed_at,
                    result,
                    pnl_micros,
                    maximum_loss_micros,
                    return_on_defined_risk: return_on_risk,
                    duration_seconds,
                    exit_trigger: payload_string(
                        &payload,
                        &[&["exit_trigger"], &["decision", "trigger"]],
                    ),
                    fees_micros: payload_i64(&payload, &[&["fees_micros"]]),
                    wave_id: payload_string(&payload, &[&["wave_id"], &["position", "wave_id"]]),
                    trigger_score: payload_f64(&payload, &[&["trigger_score"]]),
                    trigger_persistence_ms: payload_i64(&payload, &[&["trigger_persistence_ms"]]),
                    wave_age_ms: payload_i64(&payload, &[&["wave_age_ms"]]),
                    remaining_move_bps: payload_f64(&payload, &[&["remaining_move_bps"]]),
                    expected_pnl_micros: payload_f64(&payload, &[&["expected_pnl_micros"]]),
                    expected_return_on_risk: payload_f64(&payload, &[&["expected_return_on_risk"]]),
                    liquidity_score: payload_f64(&payload, &[&["liquidity_score"]]),
                    fill_uncertainty_micros: payload_i64(&payload, &[&["fill_uncertainty_micros"]]),
                    decision_latency_ms: payload_i64(&payload, &[&["decision_latency_ms"]]),
                    option_mfe_micros: payload_i64(&payload, &[&["option_mfe_micros"]]),
                    option_mae_micros: payload_i64(&payload, &[&["option_mae_micros"]]),
                    maximum_available_option_pnl_micros: payload_i64(
                        &payload,
                        &[&["maximum_available_option_pnl_micros"]],
                    ),
                    capture_ratio: payload_f64(&payload, &[&["capture_ratio"]]),
                    exit_mark_age_ms,
                    source_lag_ms,
                    gate_name: payload_string(&payload, &[&["gate_name"]]),
                    gate_allowed: payload_bool(&payload, &[&["gate_allowed"]]),
                    counterfactual_pnl_micros: payload_i64(
                        &payload,
                        &[&["counterfactual_pnl_micros"]],
                    ),
                    evidence_authority: if payload_string(&payload, &[&["wave_id"]]).is_some() {
                        "FAST_SIM_OBSERVED".to_owned()
                    } else {
                        "SIM_OBSERVED".to_owned()
                    },
                })
            },
        )
        .collect()
}

fn publish_trade_multi_learner_artifact(
    connection: &Connection,
    learning_root: &Path,
    fallback: NaiveDate,
) -> Result<(u64, PathBuf)> {
    let mut episodes = load_trade_learning_episodes(connection)?;
    episodes.extend(load_gate_learning_episodes(connection)?);
    let trained_through = trade_training_cutoff(&episodes, fallback);
    let artifact = compile_trade_learners(
        &episodes,
        trained_through,
        TRADE_LEARNER_MINIMUM_SAMPLES,
        TRADE_LEARNER_MINIMUM_DAYS,
    )?;
    let path = learning_root.join("trade-multi-learner-shadow.json");
    atomic_json(&path, &artifact)?;
    let marker = TradeLearnerArtifactMarker {
        schema_version: 1,
        marker_version: TRADE_LEARNER_ARTIFACT_MARKER_VERSION.to_owned(),
        artifact_sha256: sha256_file(&path)?,
        learner_version: artifact.learner_version.clone(),
        authority: artifact.authority.clone(),
        generated_at: artifact.generated_at,
        trained_through: artifact.trained_through,
        episode_count: artifact.episode_count,
    };
    atomic_json(
        &learning_root.join("trade-multi-learner-shadow.marker.json"),
        &marker,
    )?;
    Ok((u64::try_from(episodes.len())?, path))
}

fn load_gate_learning_episodes(connection: &Connection) -> Result<Vec<TradeLearningEpisode>> {
    let mut statement = connection.prepare(
        "SELECT counterfactual_id,trading_date,symbol,structure,result,pnl_micros,
                return_on_defined_risk,exit_trigger,maximum_loss_micros,lane,
                evidence_payload_zstd
           FROM counterfactual_trade_examples
          WHERE result!='CENSORED'
          ORDER BY trading_date,counterfactual_id",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, f64>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, i64>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, Vec<u8>>(10)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(
            |(
                id,
                trading_date,
                symbol,
                structure,
                result,
                pnl_micros,
                return_on_risk,
                exit_trigger,
                maximum_loss_micros,
                lane,
                blob,
            )| {
                let decoded = zstd::stream::decode_all(Cursor::new(blob))?;
                let payload: Value = serde_json::from_slice(&decoded).with_context(|| {
                    format!("counterfactual {id} has invalid compressed payload")
                })?;
                let opened_at = payload_timestamp(&payload, &[&["openedAt"]])
                    .with_context(|| format!("counterfactual {id} has no openedAt"))?;
                let closed_at = payload_timestamp(&payload, &[&["closedAt"]])
                    .with_context(|| format!("counterfactual {id} has no closedAt"))?;
                Ok(TradeLearningEpisode {
                    episode_id: format!("counterfactual/{id}"),
                    trade_id: id,
                    episode_class: "REJECTED_COUNTERFACTUAL".to_owned(),
                    trading_date: NaiveDate::parse_from_str(&trading_date, "%Y-%m-%d")?,
                    symbol,
                    structure: normalize_structure_label(&structure),
                    opened_at,
                    closed_at,
                    result,
                    pnl_micros,
                    maximum_loss_micros: Some(maximum_loss_micros),
                    return_on_defined_risk: Some(return_on_risk),
                    duration_seconds: Some((closed_at - opened_at).num_seconds().max(0)),
                    exit_trigger,
                    fees_micros: None,
                    wave_id: None,
                    trigger_score: None,
                    trigger_persistence_ms: None,
                    wave_age_ms: None,
                    remaining_move_bps: None,
                    expected_pnl_micros: None,
                    expected_return_on_risk: None,
                    liquidity_score: None,
                    fill_uncertainty_micros: None,
                    decision_latency_ms: None,
                    option_mfe_micros: None,
                    option_mae_micros: None,
                    maximum_available_option_pnl_micros: None,
                    capture_ratio: None,
                    exit_mark_age_ms: None,
                    source_lag_ms: None,
                    gate_name: Some(
                        match lane.as_str() {
                            "ADMISSION_EXPLORATION" => "ADMISSION_POLICY",
                            _ => "FORECAST_COMPATIBILITY",
                        }
                        .to_owned(),
                    ),
                    gate_allowed: Some(false),
                    counterfactual_pnl_micros: Some(pnl_micros),
                    evidence_authority: "RESEARCH_COUNTERFACTUAL".to_owned(),
                })
            },
        )
        .collect()
}

fn trade_training_cutoff(episodes: &[TradeLearningEpisode], fallback: NaiveDate) -> NaiveDate {
    episodes
        .iter()
        .map(|episode| episode.trading_date)
        .max()
        .unwrap_or(fallback)
}

fn payload_value<'a>(payload: &'a Value, paths: &[&[&str]]) -> Option<&'a Value> {
    paths.iter().find_map(|path| {
        path.iter()
            .try_fold(payload, |value, field| value.get(*field))
    })
}

fn normalize_structure_label(value: &str) -> String {
    let compact = value
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_uppercase)
        .collect::<String>();
    match compact.as_str() {
        "BULLCALLDEBIT" => "BULL_CALL_DEBIT",
        "BEARPUTDEBIT" => "BEAR_PUT_DEBIT",
        "BEARCALLCREDIT" => "BEAR_CALL_CREDIT",
        "BULLPUTCREDIT" => "BULL_PUT_CREDIT",
        "LONGCALL" => "LONG_CALL",
        "LONGPUT" => "LONG_PUT",
        _ => value,
    }
    .to_owned()
}

fn payload_string(payload: &Value, paths: &[&[&str]]) -> Option<String> {
    payload_value(payload, paths)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn payload_i64(payload: &Value, paths: &[&[&str]]) -> Option<i64> {
    payload_value(payload, paths).and_then(Value::as_i64)
}

fn payload_f64(payload: &Value, paths: &[&[&str]]) -> Option<f64> {
    payload_value(payload, paths)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

fn payload_bool(payload: &Value, paths: &[&[&str]]) -> Option<bool> {
    payload_value(payload, paths).and_then(Value::as_bool)
}

fn payload_timestamp(payload: &Value, paths: &[&[&str]]) -> Option<DateTime<Utc>> {
    payload_value(payload, paths)
        .and_then(Value::as_str)
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.with_timezone(&Utc))
}

fn import_position_journals(
    connection: &Connection,
    session_root: &Path,
) -> Result<BTreeSet<String>> {
    let runs_root = session_root.join("engine/runs");
    if !runs_root.is_dir() {
        return Ok(BTreeSet::new());
    }
    let mut journals = fs::read_dir(runs_root)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path().join("position-updates.t6j"))
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    journals.sort();
    let mut imported = BTreeSet::new();
    for journal in journals {
        validate_input(&journal)?;
        let mut reader = JournalReader::open(&journal)?;
        while let Some(record) = reader.read_next()? {
            let event = record.to_event()?;
            if event.event_type != "SIMULATION_POSITION_UPDATE" {
                continue;
            }
            let position = event
                .payload
                .get("position")
                .context("position update has no position")?;
            if required_string(position, "status")? != "CLOSED" {
                continue;
            }
            let decision = event
                .payload
                .get("decision")
                .context("position update has no decision")?;
            let trade_id = required_string(position, "position_id")?;
            let opened_at = required_string(position, "opened_at")?;
            let pnl_micros = required_i64(decision, "after_cost_pnl_micros")?;
            let result = match pnl_micros.cmp(&0) {
                std::cmp::Ordering::Greater => "WIN",
                std::cmp::Ordering::Less => "LOSS",
                std::cmp::Ordering::Equal => "BREAKEVEN",
            };
            connection.execute(
                "INSERT INTO trade_examples(
                   trade_id,trading_date,symbol,structure,prediction_id,candidate_id,result,
                   pnl_micros,return_on_defined_risk,sample_rank,trade_payload_zstd
                 ) VALUES(?,?,?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(trade_id) DO UPDATE SET
                   trading_date=excluded.trading_date,symbol=excluded.symbol,
                   structure=excluded.structure,prediction_id=excluded.prediction_id,
                   candidate_id=excluded.candidate_id,result=excluded.result,
                   pnl_micros=excluded.pnl_micros,
                   return_on_defined_risk=excluded.return_on_defined_risk",
                params![
                    trade_id,
                    opened_at
                        .get(..10)
                        .context("position opened_at has no date")?,
                    required_string(position, "symbol")?,
                    required_string(position, "structure")?,
                    required_string(position, "prediction_id")?,
                    required_string(position, "candidate_id")?,
                    result,
                    pnl_micros,
                    required_f64(decision, "return_on_risk")?,
                    sample_rank(trade_id),
                    zstd_json(&event.payload)?,
                ],
            )?;
            imported.insert(trade_id.to_owned());
        }
    }
    Ok(imported)
}

#[allow(clippy::too_many_lines)]
fn import_compatibility_journals(
    connection: &Connection,
    session_root: &Path,
    trading_date: &str,
) -> Result<u64> {
    let runs_root = session_root.join("engine/runs");
    if !runs_root.is_dir() {
        return Ok(0);
    }
    let mut journals = fs::read_dir(runs_root)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path().join("forecast-compatibility.t6j"))
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    journals.sort();
    let mut imported = 0_u64;
    for journal in journals {
        validate_input(&journal)?;
        let mut reader = JournalReader::open(&journal)?;
        while let Some(record) = reader.read_next()? {
            let event = record.to_event()?;
            if event.event_type != "FORECAST_COMPATIBILITY_OBSERVATION" {
                continue;
            }
            let payload = &event.payload;
            let summary = payload
                .get("summary")
                .context("compatibility observation has no summary")?;
            let evidence = summary
                .get("evidence")
                .and_then(Value::as_array)
                .context("compatibility summary has no evidence")?;
            let evaluations = payload
                .get("evaluations")
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .filter_map(|row| {
                            Some((required_string(row, "candidateId").ok()?.to_owned(), row))
                        })
                        .collect::<BTreeMap<_, _>>()
                })
                .unwrap_or_default();
            let horizon_seconds = required_i64(payload, "horizonSeconds")?;
            let source_price = required_f64(payload, "sourcePrice")?;
            let symbol = required_string(payload, "symbol")?;
            let evaluated_candidates = payload
                .get("performance")
                .and_then(|value| value.get("evaluatedCandidates"))
                .and_then(Value::as_u64)
                .unwrap_or_default();
            let evaluation_micros = payload
                .get("performance")
                .and_then(|value| value.get("spreadEvaluationMicros"))
                .and_then(Value::as_u64)
                .unwrap_or_default();
            let estimated_micros_per_candidate = if evaluated_candidates == 0 {
                0
            } else {
                evaluation_micros / evaluated_candidates
            };
            for item in evidence {
                let compatibility_id = required_string(item, "compatibilityId")?;
                let forecast_id = required_string(item, "forecastId")?;
                let candidate_id = required_string(item, "candidateId")?;
                let structure_kind = required_string(item, "structureKind")?;
                let disposition = required_string(item, "disposition")?;
                let rejected = matches!(disposition, "SHADOW_REJECT" | "REJECT");
                let spread_rejection =
                    rejected && !matches!(structure_kind, "LONG_CALL" | "LONG_PUT");
                let evaluation = evaluations.get(candidate_id).copied();
                let modeled_expected_pnl = evaluation
                    .and_then(|row| row.get("expectedPnl"))
                    .and_then(Value::as_f64);
                let hierarchy_score = evaluation
                    .and_then(|row| row.get("shadowHierarchicalScore"))
                    .and_then(|value| value.get("totalScore"))
                    .and_then(Value::as_f64);
                let barrier = item.get("primaryBarrier").filter(|value| !value.is_null());
                let barrier_side = barrier
                    .and_then(|value| value.get("side"))
                    .and_then(Value::as_str);
                let barrier_price = barrier
                    .and_then(|value| value.get("price"))
                    .and_then(Value::as_f64);
                let realized_touched = match (barrier_side, barrier_price) {
                    (Some(side), Some(price)) => realized_barrier_touch(
                        connection,
                        forecast_id,
                        horizon_seconds,
                        source_price,
                        side,
                        price,
                    )?,
                    _ => None,
                };
                let remote_barrier_reached =
                    realized_touched.map(|touched| spread_rejection && touched);
                let rejected_positive_modeled_ev =
                    spread_rejection && modeled_expected_pnl.is_some_and(|value| value > 0.0);
                let retained_evidence = json!({
                    "forecastCompatibility": item,
                    "tradeQualification": evaluation
                        .and_then(|row| row.get("tradeQualification")),
                });
                connection.execute(
                    "INSERT INTO compatibility_examples(
                       compatibility_id,forecast_id,horizon_seconds,trading_date,symbol,
                       candidate_id,structure_kind,objective,disposition,gate_mode,source_price,
                       barrier_side,barrier_price,normalized_distance,raw_probability_touch,
                       probability_touch,confidence_lower,confidence_upper,modeled_expected_pnl,
                       realized_touched,remote_barrier_reached,rejected_positive_modeled_ev,
                       hierarchy_score,estimated_compute_saved_micros,sample_rank,evidence_payload_zstd
                     ) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
                     ON CONFLICT(compatibility_id) DO UPDATE SET
                       disposition=excluded.disposition,gate_mode=excluded.gate_mode,
                       modeled_expected_pnl=excluded.modeled_expected_pnl,
                       realized_touched=excluded.realized_touched,
                       remote_barrier_reached=excluded.remote_barrier_reached,
                       rejected_positive_modeled_ev=excluded.rejected_positive_modeled_ev,
                       hierarchy_score=excluded.hierarchy_score,
                       estimated_compute_saved_micros=excluded.estimated_compute_saved_micros,
                       evidence_payload_zstd=excluded.evidence_payload_zstd",
                    params![
                        compatibility_id,
                        forecast_id,
                        horizon_seconds,
                        trading_date,
                        symbol,
                        candidate_id,
                        structure_kind,
                        required_string(item, "objective")?,
                        disposition,
                        required_string(item, "gateMode")?,
                        source_price,
                        barrier_side,
                        barrier_price,
                        barrier
                            .and_then(|value| value.get("normalizedDistance"))
                            .and_then(Value::as_f64),
                        barrier
                            .and_then(|value| value.get("rawProbabilityTouch"))
                            .and_then(Value::as_f64),
                        barrier
                            .and_then(|value| value.get("probabilityTouch"))
                            .and_then(Value::as_f64),
                        barrier
                            .and_then(|value| value.get("confidenceLower"))
                            .and_then(Value::as_f64),
                        barrier
                            .and_then(|value| value.get("confidenceUpper"))
                            .and_then(Value::as_f64),
                        modeled_expected_pnl,
                        realized_touched.map(i64::from),
                        remote_barrier_reached.map(i64::from),
                        i64::from(rejected_positive_modeled_ev),
                        hierarchy_score,
                        if spread_rejection {
                            i64::try_from(estimated_micros_per_candidate).unwrap_or(i64::MAX)
                        } else {
                            0
                        },
                        sample_rank(compatibility_id),
                        zstd_json(&retained_evidence)?,
                    ],
                )?;
                imported = imported.saturating_add(1);
            }
        }
    }
    Ok(imported)
}

#[allow(clippy::too_many_lines)]
fn import_counterfactual_journals(connection: &Connection, session_root: &Path) -> Result<u64> {
    let runs_root = session_root.join("engine/runs");
    if !runs_root.is_dir() {
        return Ok(0);
    }
    let mut journals = fs::read_dir(runs_root)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path().join("compatibility-counterfactuals.t6j"))
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    journals.sort();
    let mut imported = 0_u64;
    for journal in journals {
        validate_input(&journal)?;
        let mut reader = JournalReader::open(&journal)?;
        while let Some(record) = reader.read_next()? {
            let event = record.to_event()?;
            if !matches!(
                event.event_type.as_str(),
                "COUNTERFACTUAL_COMPATIBILITY_TRADE_OUTCOME"
                    | "COUNTERFACTUAL_RESEARCH_TRADE_OUTCOME"
            ) {
                continue;
            }
            let payload = &event.payload;
            if required_string(payload, "authority")? != "RESEARCH_ONLY_NO_EXECUTION_AUTHORITY" {
                bail!("counterfactual outcome attempted to claim execution authority")
            }
            let counterfactual_id = required_string(payload, "counterfactualId")?;
            let opened_at = required_string(payload, "openedAt")?;
            let sampling = payload.get("sampling").unwrap_or(&Value::Null);
            let entry = payload.get("entryEvidence").unwrap_or(&Value::Null);
            connection.execute(
                "INSERT INTO counterfactual_trade_examples(
                   counterfactual_id,compatibility_id,trading_date,symbol,structure,
                   prediction_id,candidate_id,result,pnl_micros,return_on_defined_risk,
                   exit_trigger,maximum_loss_micros,campaign_id,eligible_rejected_count,
                   eligible_stratum_count,sampled_count,inclusion_probability,
                   sampling_policy_version,sampling_hash,structure_family,
                   barrier_distance_bucket,objective,lane,modeled_expected_pnl_micros,
                   stressed_expected_pnl_micros,entry_expected_return_on_risk,
                   liquidity_score,fill_uncertainty_micros,horizon_seconds,regime,
                   sample_rank,evidence_payload_zstd
                 ) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
                 ON CONFLICT(counterfactual_id) DO UPDATE SET
                   result=excluded.result,pnl_micros=excluded.pnl_micros,
                   return_on_defined_risk=excluded.return_on_defined_risk,
                   exit_trigger=excluded.exit_trigger,
                   campaign_id=excluded.campaign_id,
                   eligible_rejected_count=excluded.eligible_rejected_count,
                   eligible_stratum_count=excluded.eligible_stratum_count,
                   sampled_count=excluded.sampled_count,
                   inclusion_probability=excluded.inclusion_probability,
                   sampling_policy_version=excluded.sampling_policy_version,
                   sampling_hash=excluded.sampling_hash,
                   structure_family=excluded.structure_family,
                   barrier_distance_bucket=excluded.barrier_distance_bucket,
                   objective=excluded.objective,
                   lane=excluded.lane,
                   modeled_expected_pnl_micros=excluded.modeled_expected_pnl_micros,
                   stressed_expected_pnl_micros=excluded.stressed_expected_pnl_micros,
                   entry_expected_return_on_risk=excluded.entry_expected_return_on_risk,
                   liquidity_score=excluded.liquidity_score,
                   fill_uncertainty_micros=excluded.fill_uncertainty_micros,
                   horizon_seconds=excluded.horizon_seconds,
                   regime=excluded.regime,
                   evidence_payload_zstd=excluded.evidence_payload_zstd",
                params![
                    counterfactual_id,
                    required_string(payload, "compatibilityId")?,
                    opened_at
                        .get(..10)
                        .context("counterfactual openedAt has no date")?,
                    required_string(payload, "symbol")?,
                    required_string(payload, "structure")?,
                    required_string(payload, "predictionId")?,
                    required_string(payload, "candidateId")?,
                    required_string(payload, "result")?,
                    required_i64(payload, "realizedPnlMicros")?,
                    required_f64(payload, "returnOnRisk")?,
                    payload.get("exitTrigger").and_then(Value::as_str),
                    required_i64(payload, "maximumLossMicros")?,
                    sampling
                        .get("campaignId")
                        .and_then(Value::as_str)
                        .unwrap_or("LEGACY_UNSTRATIFIED"),
                    sampling
                        .get("eligibleRejectedCount")
                        .and_then(Value::as_u64)
                        .and_then(|value| i64::try_from(value).ok())
                        .unwrap_or_default(),
                    sampling
                        .get("eligibleStratumCount")
                        .and_then(Value::as_u64)
                        .and_then(|value| i64::try_from(value).ok())
                        .unwrap_or_default(),
                    sampling
                        .get("sampledCount")
                        .and_then(Value::as_u64)
                        .and_then(|value| i64::try_from(value).ok())
                        .unwrap_or_default(),
                    sampling.get("inclusionProbability").and_then(Value::as_f64),
                    sampling
                        .get("samplingPolicyVersion")
                        .and_then(Value::as_str)
                        .unwrap_or("LEGACY_UNSTRATIFIED"),
                    sampling
                        .get("samplingHash")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                    sampling
                        .get("structureFamily")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                    sampling
                        .get("barrierDistanceBucket")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                    sampling
                        .get("objective")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                    payload
                        .get("lane")
                        .and_then(Value::as_str)
                        .unwrap_or("COMPATIBILITY"),
                    entry
                        .get("modeledExpectedPnlMicros")
                        .and_then(Value::as_f64),
                    entry
                        .get("stressedExpectedPnlMicros")
                        .and_then(Value::as_f64),
                    entry.get("expectedReturnOnRisk").and_then(Value::as_f64),
                    entry.get("liquidityScore").and_then(Value::as_f64),
                    entry.get("fillUncertaintyMicros").and_then(Value::as_i64),
                    entry
                        .get("horizonSeconds")
                        .and_then(Value::as_u64)
                        .and_then(|value| i64::try_from(value).ok()),
                    entry.get("regime").and_then(Value::as_str).unwrap_or(""),
                    sample_rank(counterfactual_id),
                    zstd_json(payload)?,
                ],
            )?;
            imported = imported.saturating_add(1);
        }
    }
    Ok(imported)
}

impl AfterCostEdgeAccumulator {
    fn observe(&mut self, trading_date: &str, pnl_micros: f64) {
        self.days.insert(trading_date.to_owned());
        self.pnls.push(pnl_micros);
        if pnl_micros > 0.0 {
            self.wins = self.wins.saturating_add(1);
            self.win_sum += pnl_micros;
        } else if pnl_micros < 0.0 {
            self.losses = self.losses.saturating_add(1);
            self.loss_sum += pnl_micros;
        }
    }
}

#[allow(clippy::cast_precision_loss)]
fn sample_variance(values: &[f64], mean: f64) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    values
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / (values.len() - 1) as f64
}

#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
fn publish_after_cost_edge_artifact(connection: &Connection, learning_root: &Path) -> Result<()> {
    let mut statement = connection.prepare(
        "SELECT trading_date,structure,COALESCE(horizon_seconds,0),COALESCE(regime,''),
                pnl_micros
         FROM counterfactual_trade_examples
         WHERE lane='ADMISSION_EXPLORATION' AND result!='CENSORED'
         ORDER BY trading_date,counterfactual_id",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut accumulators = BTreeMap::<String, AfterCostEdgeAccumulator>::new();
    for (date, structure, horizon, regime, pnl) in rows {
        let keys = [
            ("GLOBAL".to_owned(), "GLOBAL"),
            (format!("STRUCTURE/{structure}"), "STRUCTURE"),
            (
                format!("STRUCTURE_HORIZON/{structure}/{horizon}"),
                "STRUCTURE_HORIZON",
            ),
            (
                format!("STRUCTURE_HORIZON_REGIME/{structure}/{horizon}/{regime}"),
                "STRUCTURE_HORIZON_REGIME",
            ),
        ];
        for (key, hierarchy) in keys {
            let accumulator = accumulators.entry(key).or_default();
            hierarchy.clone_into(&mut accumulator.hierarchy);
            accumulator.observe(&date, pnl as f64);
        }
    }
    let (global_mean, global_variance) = accumulators.get("GLOBAL").map_or((0.0, 0.0), |row| {
        let mean = row.pnls.iter().sum::<f64>() / row.pnls.len().max(1) as f64;
        (mean, sample_variance(&row.pnls, mean))
    });
    let mut segments = accumulators
        .into_iter()
        .map(|(segment, row)| {
            let samples = u64::try_from(row.pnls.len()).unwrap_or(u64::MAX);
            let evidence_days = u64::try_from(row.days.len()).unwrap_or(u64::MAX);
            let mean = row.pnls.iter().sum::<f64>() / row.pnls.len().max(1) as f64;
            let variance = sample_variance(&row.pnls, mean);
            let shrunk = if row.hierarchy == "GLOBAL" {
                mean
            } else {
                (mean * samples as f64 + global_mean * AFTER_COST_EDGE_PRIOR_STRENGTH)
                    / (samples as f64 + AFTER_COST_EDGE_PRIOR_STRENGTH)
            };
            let uncertainty_variance = if variance > 0.0 {
                variance
            } else {
                global_variance
            };
            let conservative = (samples > 1)
                .then(|| shrunk - 1.96 * (uncertainty_variance / samples as f64).sqrt());
            let status = if samples < AFTER_COST_EDGE_MINIMUM_SAMPLES
                || evidence_days < AFTER_COST_EDGE_MINIMUM_DAYS
            {
                "INSUFFICIENT_EVIDENCE"
            } else if conservative.is_some_and(|edge| edge > 0.0) {
                "REVIEW_ELIGIBLE"
            } else {
                "NO_CONSERVATIVE_EDGE"
            };
            AfterCostEdgeSegment {
                segment,
                hierarchy: row.hierarchy,
                samples,
                evidence_days,
                wins: row.wins,
                win_rate: row.wins as f64 / samples.max(1) as f64,
                mean_after_cost_pnl_micros: mean,
                average_win_micros: (row.wins > 0).then(|| row.win_sum / row.wins as f64),
                average_loss_micros: (row.losses > 0).then(|| row.loss_sum / row.losses as f64),
                shrunk_after_cost_edge_micros: shrunk,
                conservative_edge_lower_95_micros: conservative,
                status,
            }
        })
        .collect::<Vec<_>>();
    segments.sort_by(|left, right| left.segment.cmp(&right.segment));
    atomic_json(
        &learning_root.join("after-cost-edge-shadow.json"),
        &AfterCostEdgeArtifact {
            schema_version: 1,
            model_version: AFTER_COST_EDGE_VERSION,
            authority: AFTER_COST_EDGE_AUTHORITY,
            generated_at: Utc::now(),
            source_lane: "ADMISSION_EXPLORATION",
            minimum_samples: AFTER_COST_EDGE_MINIMUM_SAMPLES,
            minimum_evidence_days: AFTER_COST_EDGE_MINIMUM_DAYS,
            segments,
        },
    )
}

fn realized_barrier_touch(
    connection: &Connection,
    forecast_id: &str,
    horizon_seconds: i64,
    source_price: f64,
    side: &str,
    barrier_price: f64,
) -> Result<Option<bool>> {
    let compressed = connection
        .query_row(
            "SELECT outcome_payload_zstd FROM forecast_examples
             WHERE forecast_id=?1 AND horizon_seconds=?2",
            params![forecast_id, horizon_seconds],
            |row| row.get::<_, Option<Vec<u8>>>(0),
        )
        .optional()?
        .flatten();
    let Some(compressed) = compressed else {
        return Ok(None);
    };
    let outcome: Value = serde_json::from_slice(&zstd::stream::decode_all(compressed.as_slice())?)?;
    let path = outcome
        .get("path")
        .context("forecast outcome has no path")?;
    let touched = match side {
        "UPSIDE" => {
            let excursion = required_f64(path, "maximumUpsideExcursion")?;
            source_price * (1.0 + excursion) >= barrier_price
        }
        "DOWNSIDE" => {
            let excursion = required_f64(path, "maximumDownsideExcursion")?;
            source_price * (1.0 - excursion) <= barrier_price
        }
        _ => bail!("compatibility evidence has invalid barrier side"),
    };
    Ok(Some(touched))
}

fn prune_learning_store(connection: &Connection) -> Result<()> {
    connection.execute(
        "DELETE FROM counterfactual_trade_examples WHERE rowid IN (
           SELECT rowid FROM counterfactual_trade_examples
           ORDER BY sample_rank DESC LIMIT MAX(0, (SELECT COUNT(*) FROM counterfactual_trade_examples) - ?)
         )",
        [MAX_COUNTERFACTUAL_TRADE_EXAMPLES],
    )?;
    connection.execute(
        "DELETE FROM compatibility_examples WHERE rowid IN (
           SELECT rowid FROM (
             SELECT rowid, ROW_NUMBER() OVER (
               PARTITION BY structure_kind, objective ORDER BY sample_rank ASC
             ) AS bucket_rank
             FROM compatibility_examples
           ) WHERE bucket_rank > ?
         )",
        [MAX_COMPATIBILITY_EXAMPLES_PER_STRUCTURE],
    )?;
    connection.execute(
        "DELETE FROM compatibility_examples WHERE rowid IN (
           SELECT rowid FROM compatibility_examples
           ORDER BY sample_rank DESC LIMIT MAX(0, (SELECT COUNT(*) FROM compatibility_examples) - ?)
         )",
        [MAX_COMPATIBILITY_EXAMPLES],
    )?;
    connection.execute(
        "DELETE FROM barrier_examples WHERE rowid IN (
           SELECT rowid FROM (
             SELECT rowid, ROW_NUMBER() OVER (
               PARTITION BY horizon_seconds, side, normalized_distance ORDER BY sample_rank ASC
             ) AS bucket_rank
             FROM barrier_examples
           ) WHERE bucket_rank > ?
         )",
        [MAX_BARRIER_EXAMPLES_PER_BUCKET],
    )?;
    connection.execute(
        "DELETE FROM barrier_examples WHERE rowid IN (
           SELECT rowid FROM barrier_examples
           ORDER BY sample_rank DESC LIMIT MAX(0, (SELECT COUNT(*) FROM barrier_examples) - ?)
         )",
        [MAX_BARRIER_EXAMPLES],
    )?;
    connection.execute(
        "DELETE FROM forecast_examples WHERE rowid IN (
           SELECT rowid FROM (
             SELECT rowid, ROW_NUMBER() OVER (
               PARTITION BY horizon_seconds, regime ORDER BY sample_rank ASC
             ) AS bucket_rank
             FROM forecast_examples
           ) WHERE bucket_rank > ?
         )",
        [MAX_FORECAST_EXAMPLES_PER_BUCKET],
    )?;
    connection.execute(
        "DELETE FROM forecast_examples WHERE rowid IN (
           SELECT rowid FROM forecast_examples
           ORDER BY sample_rank DESC LIMIT MAX(0, (SELECT COUNT(*) FROM forecast_examples) - ?)
         )",
        [MAX_FORECAST_EXAMPLES],
    )?;
    connection.execute(
        "DELETE FROM model_forecast_examples WHERE rowid IN (
           SELECT rowid FROM model_forecast_examples
           ORDER BY sample_rank DESC LIMIT MAX(0, (SELECT COUNT(*) FROM model_forecast_examples) - ?)
         )",
        [MAX_MODEL_FORECAST_EXAMPLES],
    )?;
    connection.execute(
        "DELETE FROM trade_examples WHERE rowid IN (
           SELECT rowid FROM trade_examples
           ORDER BY sample_rank DESC LIMIT MAX(0, (SELECT COUNT(*) FROM trade_examples) - ?)
         )",
        [MAX_TRADE_EXAMPLES],
    )?;
    connection.execute(
        "DELETE FROM calibration_observations WHERE rowid IN (
           SELECT rowid FROM (
             SELECT rowid, ROW_NUMBER() OVER (
               PARTITION BY horizon_seconds ORDER BY outcome_timestamp DESC, forecast_id DESC
             ) AS horizon_rank
             FROM calibration_observations
           ) WHERE horizon_rank > ?
         )",
        [i64::try_from(MAXIMUM_CONFORMAL_SAMPLES_PER_HORIZON)?],
    )?;
    Ok(())
}

fn rebuild_conformal_state(connection: &Connection, learning_root: &Path) -> Result<()> {
    let mut calibrator = AdaptiveConformalCalibrator::new(
        CONFORMAL_VERSION,
        MINIMUM_CONFORMAL_SAMPLES,
        MAXIMUM_CONFORMAL_SAMPLES_PER_HORIZON,
    )?;
    let mut statement = connection.prepare(
        "SELECT horizon_seconds,raw_quantiles_json,served_quantiles_json,realized_return
         FROM calibration_observations ORDER BY outcome_timestamp,forecast_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, f64>(3)?,
        ))
    })?;
    for row in rows {
        let (horizon, raw, served, realized_return) = row?;
        calibrator.observe_quantiles(
            u32::try_from(horizon)?,
            &serde_json::from_str::<ReturnQuantiles>(&raw)?,
            &serde_json::from_str::<ReturnQuantiles>(&served)?,
            realized_return,
        )?;
    }
    atomic_json(
        &learning_root
            .join("calibration")
            .join("adaptive-conformal-state.json"),
        &calibrator,
    )
}

fn rebuild_direction_state(connection: &Connection, learning_root: &Path) -> Result<()> {
    let mut calibrator = AdaptiveDirectionCalibrator::new(
        DIRECTION_CALIBRATION_VERSION,
        MINIMUM_DIRECTION_SAMPLES,
        MAXIMUM_DIRECTION_SAMPLES_PER_HORIZON,
    )?;
    let mut statement = connection.prepare(
        "SELECT trading_date,symbol,horizon_seconds,forecast_payload_zstd,realized_return
         FROM forecast_examples
         WHERE realized_return IS NOT NULL
         ORDER BY trading_date,symbol,horizon_seconds,sample_rank,forecast_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, Vec<u8>>(3)?,
            row.get::<_, f64>(4)?,
        ))
    })?;
    let mut retained_blocks = BTreeSet::new();
    for row in rows {
        let (trading_date, symbol, horizon, compressed, realized_return) = row?;
        let payload: Value =
            serde_json::from_slice(&zstd::stream::decode_all(compressed.as_slice())?)?;
        let Some(probability_up) = payload
            .get("horizon")
            .and_then(|value| value.get("rawProbabilityUp"))
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite() && (0.0..=1.0).contains(value))
        else {
            continue;
        };
        let Some(bin) = direction_calibration_bin(probability_up) else {
            continue;
        };
        if !retained_blocks.insert((trading_date, symbol, horizon, bin)) {
            continue;
        }
        calibrator.observe_probability(u32::try_from(horizon)?, probability_up, realized_return)?;
    }
    atomic_json(
        &learning_root
            .join("calibration")
            .join("adaptive-direction-state.json"),
        &calibrator,
    )
}

fn direction_calibration_bin(probability_up: f64) -> Option<u8> {
    [0.0, 0.45, 0.50, 0.55, 0.65, 1.000_000_1]
        .windows(2)
        .position(|edges| probability_up >= edges[0] && probability_up < edges[1])
        .and_then(|index| u8::try_from(index).ok())
}

#[derive(Clone, Copy, Debug)]
struct HazardEpisode {
    censor_seconds: u32,
    first_touch_seconds: Option<f64>,
}

#[allow(clippy::too_many_lines, clippy::cast_precision_loss)]
fn rebuild_barrier_hazard_model(
    connection: &Connection,
    learning_root: &Path,
    database: &Path,
) -> Result<()> {
    let episode_cte = "WITH forecast_identity AS (
           SELECT forecast_id,MIN(trading_date) AS trading_date,MIN(symbol) AS symbol,
                  MIN(decision_timestamp) AS decision_timestamp
           FROM forecast_examples GROUP BY forecast_id
         ), episodes AS (
           SELECT b.forecast_id,f.trading_date,f.symbol,f.decision_timestamp,
                  b.side,b.normalized_distance,
                  MAX(CASE WHEN b.censor_seconds > 0 THEN b.censor_seconds
                           ELSE b.horizon_seconds END) AS censor_seconds,
                  MIN(b.first_touch_seconds) AS first_touch_seconds
           FROM barrier_examples b JOIN forecast_identity f USING(forecast_id)
           GROUP BY b.forecast_id,b.side,b.normalized_distance
         )";
    let raw_episode_count = u64::try_from(connection.query_row::<i64, _, _>(
        &format!("{episode_cte} SELECT COUNT(*) FROM episodes"),
        [],
        |row| row.get(0),
    )?)?;
    let mut statement = connection.prepare(&format!(
        "{episode_cte}, ranked AS (
           SELECT *,ROW_NUMBER() OVER (
             PARTITION BY trading_date,symbol,side,normalized_distance,
                          strftime('%Y-%m-%dT%H:%M:00',decision_timestamp)
             ORDER BY decision_timestamp,forecast_id
           ) AS thinning_rank
           FROM episodes
         )
         SELECT side,normalized_distance,censor_seconds,first_touch_seconds
         FROM ranked WHERE thinning_rank=1
         ORDER BY side,normalized_distance,decision_timestamp,forecast_id"
    ))?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, f64>(1)?,
            HazardEpisode {
                censor_seconds: u32::try_from(row.get::<_, i64>(2)?).unwrap_or_default(),
                first_touch_seconds: row.get(3)?,
            },
        ))
    })?;
    let mut grouped = BTreeMap::<(String, String), Vec<HazardEpisode>>::new();
    for row in rows {
        let (side, distance, episode) = row?;
        let distance_key = format!("{distance:.6}");
        grouped
            .entry((side, distance_key))
            .or_default()
            .push(episode);
    }
    let artifact_path = learning_root.join("barrier-hazard-shadow.json");
    if grouped.is_empty() {
        if artifact_path.is_file() {
            fs::remove_file(artifact_path)?;
        }
        return Ok(());
    }
    let training_cutoff_date: String = connection.query_row(
        "SELECT MAX(f.trading_date) FROM forecast_examples f
         WHERE EXISTS(SELECT 1 FROM barrier_examples b WHERE b.forecast_id=f.forecast_id)",
        [],
        |row| row.get(0),
    )?;
    validate_date(&training_cutoff_date)?;
    let evidence_days = u64::try_from(connection.query_row::<i64, _, _>(
        "SELECT COUNT(DISTINCT f.trading_date) FROM forecast_examples f
         WHERE EXISTS(SELECT 1 FROM barrier_examples b WHERE b.forecast_id=f.forecast_id)",
        [],
        |row| row.get(0),
    )?)?;
    let mut bins = Vec::new();
    let mut total_episodes = 0_u64;
    for ((side, distance_key), episodes) in grouped {
        let side = match side.as_str() {
            "UPSIDE" => BarrierSide::Upside,
            "DOWNSIDE" => BarrierSide::Downside,
            _ => bail!("barrier learning evidence has invalid side"),
        };
        let episode_count = u64::try_from(episodes.len())?;
        total_episodes = total_episodes.saturating_add(episode_count);
        let mut intervals = Vec::new();
        let mut start_seconds = 0_u32;
        for end_seconds in BARRIER_TIME_GRID_SECONDS {
            let mut at_risk = 0_u64;
            let mut events = 0_u64;
            for episode in &episodes {
                let touch = episode.first_touch_seconds;
                let event_in_interval = touch.is_some_and(|seconds| {
                    seconds > f64::from(start_seconds) && seconds <= f64::from(end_seconds)
                });
                let survived_to_start =
                    touch.is_none_or(|seconds| seconds > f64::from(start_seconds));
                let interval_observed = episode.censor_seconds >= end_seconds || event_in_interval;
                if survived_to_start && interval_observed {
                    at_risk = at_risk.saturating_add(1);
                    events = events.saturating_add(u64::from(event_in_interval));
                }
            }
            if at_risk == 0 {
                break;
            }
            let probability = events as f64 / at_risk as f64;
            let (confidence_lower, confidence_upper) = wilson_interval(probability, at_risk);
            intervals.push(BarrierHazardInterval {
                start_seconds,
                end_seconds,
                at_risk,
                events,
                hazard_probability: probability,
                confidence_lower,
                confidence_upper,
            });
            start_seconds = end_seconds;
        }
        if !intervals.is_empty() {
            bins.push(BarrierHazardBin {
                side,
                normalized_distance: distance_key.parse()?,
                episode_count,
                intervals,
            });
        }
    }
    let artifact = BarrierHazardModelArtifact {
        schema_version: BARRIER_HAZARD_MODEL_SCHEMA_VERSION,
        status: "SHADOW".to_owned(),
        authority: BARRIER_HAZARD_AUTHORITY.to_owned(),
        model_version: BARRIER_HAZARD_MODEL_VERSION.to_owned(),
        generated_at: Utc::now(),
        training_cutoff_date,
        evidence_days,
        raw_episode_count,
        effective_training_episode_count: total_episodes,
        thinning_policy_version: HAZARD_THINNING_POLICY_VERSION.to_owned(),
        episode_count: total_episodes,
        source_database_sha256: sha256_file(database)?,
        bins,
    };
    atomic_json(&artifact_path, &artifact)
}

#[derive(Clone, Debug)]
struct ConditionalHazardTrainingRow {
    features: BTreeMap<String, f64>,
    label: f64,
}

#[allow(clippy::too_many_lines)]
fn rebuild_conditional_hazard_model(
    connection: &Connection,
    learning_root: &Path,
    database: &Path,
) -> Result<()> {
    let artifact_path = learning_root.join("conditional-hazard-shadow.json");
    let mut statement = connection.prepare(
        "WITH anchors AS (
           SELECT forecast_id,MIN(horizon_seconds) AS anchor_horizon
           FROM forecast_examples GROUP BY forecast_id
         ), forecast_identity AS (
           SELECT f.forecast_id,f.trading_date,f.symbol,f.decision_timestamp,
                  f.forecast_payload_zstd
           FROM forecast_examples f JOIN anchors a
             ON a.forecast_id=f.forecast_id AND a.anchor_horizon=f.horizon_seconds
         ), episodes AS (
           SELECT b.forecast_id,f.trading_date,f.symbol,f.decision_timestamp,
                  f.forecast_payload_zstd,b.side,b.normalized_distance,
                  MAX(CASE WHEN b.censor_seconds > 0 THEN b.censor_seconds
                           ELSE b.horizon_seconds END) AS censor_seconds,
                  MIN(b.first_touch_seconds) AS first_touch_seconds
           FROM barrier_examples b JOIN forecast_identity f USING(forecast_id)
           GROUP BY b.forecast_id,b.side,b.normalized_distance
         ), ranked AS (
           SELECT *,ROW_NUMBER() OVER (
             PARTITION BY trading_date,symbol,side,normalized_distance,
                          strftime('%Y-%m-%dT%H:%M:00',decision_timestamp)
             ORDER BY decision_timestamp,forecast_id
           ) AS thinning_rank
           FROM episodes
         )
         SELECT trading_date,side,normalized_distance,censor_seconds,first_touch_seconds,
                forecast_payload_zstd
         FROM ranked WHERE thinning_rank=1
         ORDER BY trading_date,decision_timestamp,forecast_id,side,normalized_distance",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, f64>(2)?,
            u32::try_from(row.get::<_, i64>(3)?).unwrap_or_default(),
            row.get::<_, Option<f64>>(4)?,
            row.get::<_, Vec<u8>>(5)?,
        ))
    })?;
    let mut training = Vec::new();
    let mut evidence_dates = BTreeSet::new();
    for row in rows {
        let (trading_date, side, distance, censor_seconds, first_touch_seconds, compressed) = row?;
        let payload: Value =
            serde_json::from_slice(&zstd::stream::decode_all(compressed.as_slice())?)?;
        let Some(mut features) = market_state_feature_map(&payload) else {
            continue;
        };
        evidence_dates.insert(trading_date);
        features.insert(
            "barrier.side".to_owned(),
            if side == "UPSIDE" { 1.0 } else { -1.0 },
        );
        features.insert("barrier.normalized_distance".to_owned(), distance);
        let mut start_seconds = 0_u32;
        for end_seconds in BARRIER_TIME_GRID_SECONDS {
            let event_in_interval = first_touch_seconds.is_some_and(|seconds| {
                seconds > f64::from(start_seconds) && seconds <= f64::from(end_seconds)
            });
            let survived_to_start =
                first_touch_seconds.is_none_or(|seconds| seconds > f64::from(start_seconds));
            let interval_observed = censor_seconds >= end_seconds || event_in_interval;
            if survived_to_start && interval_observed {
                let mut interval_features = features.clone();
                interval_features
                    .insert("hazard.start_seconds".to_owned(), f64::from(start_seconds));
                interval_features.insert("hazard.end_seconds".to_owned(), f64::from(end_seconds));
                training.push(ConditionalHazardTrainingRow {
                    features: interval_features,
                    label: f64::from(event_in_interval),
                });
            }
            if event_in_interval {
                break;
            }
            start_seconds = end_seconds;
        }
    }
    if training.len() < CONDITIONAL_HAZARD_MINIMUM_ROWS || evidence_dates.len() < 2 {
        if artifact_path.is_file() {
            fs::remove_file(artifact_path)?;
        }
        return Ok(());
    }
    let model = train_boosted_stumps(&training)?;
    let training_cutoff_date = evidence_dates
        .last()
        .context("conditional hazard evidence has no trading date")?
        .clone();
    let artifact = FeatureConditionedHazardArtifact {
        schema_version: CONDITIONAL_HAZARD_SCHEMA_VERSION,
        status: "SHADOW".to_owned(),
        authority: CONDITIONAL_HAZARD_AUTHORITY.to_owned(),
        model_version: CONDITIONAL_HAZARD_MODEL_VERSION.to_owned(),
        feature_contract_version: MARKET_STATE_VERSION.to_owned(),
        generated_at: Utc::now(),
        training_cutoff_date,
        evidence_days: u64::try_from(evidence_dates.len())?,
        training_rows: u64::try_from(training.len())?,
        source_database_sha256: sha256_file(database)?,
        model,
    };
    atomic_json(&artifact_path, &artifact)
}

fn market_state_feature_map(payload: &Value) -> Option<BTreeMap<String, f64>> {
    let state = payload.get("marketState")?;
    if state.get("version").and_then(Value::as_str) != Some(MARKET_STATE_VERSION) {
        return None;
    }
    let mut features = BTreeMap::new();
    for feature in state.get("features")?.as_array()? {
        let name = feature.get("name")?.as_str()?;
        if let Some(value) = feature.get("value").and_then(Value::as_f64) {
            features.insert(name.to_owned(), value);
        }
    }
    (!features.is_empty()).then_some(features)
}

#[allow(clippy::cast_precision_loss)]
fn train_boosted_stumps(rows: &[ConditionalHazardTrainingRow]) -> Result<BoostedBinaryModel> {
    let positives = rows.iter().map(|row| row.label).sum::<f64>();
    let prevalence = ((positives + 0.5) / (rows.len() as f64 + 1.0)).clamp(1e-6, 1.0 - 1e-6);
    let base_logit = (prevalence / (1.0 - prevalence)).ln();
    let mut logits = vec![base_logit; rows.len()];
    let feature_names = rows
        .iter()
        .flat_map(|row| row.features.keys().cloned())
        .collect::<BTreeSet<_>>();
    let mut stumps = Vec::new();
    for _ in 0..CONDITIONAL_HAZARD_MAXIMUM_STUMPS {
        let residuals = rows
            .iter()
            .zip(&logits)
            .map(|(row, logit)| row.label - logistic(*logit))
            .collect::<Vec<_>>();
        let mut best: Option<(f64, DecisionStump)> = None;
        for feature_name in &feature_names {
            let mut observed = rows
                .iter()
                .filter_map(|row| row.features.get(feature_name).copied())
                .collect::<Vec<_>>();
            if observed.len() < 2 {
                continue;
            }
            observed.sort_by(f64::total_cmp);
            let threshold = observed[observed.len() / 2];
            let mut left = Vec::new();
            let mut right = Vec::new();
            let mut missing = Vec::new();
            for (row, residual) in rows.iter().zip(&residuals) {
                match row.features.get(feature_name) {
                    Some(value) if *value <= threshold => left.push(*residual),
                    Some(_) => right.push(*residual),
                    None => missing.push(*residual),
                }
            }
            if left.is_empty() || right.is_empty() {
                continue;
            }
            let left_value = bounded_mean(&left);
            let right_value = bounded_mean(&right);
            let missing_value = bounded_mean(&missing);
            let error = rows
                .iter()
                .zip(&residuals)
                .map(|(row, residual)| {
                    let predicted = row
                        .features
                        .get(feature_name)
                        .map_or(missing_value, |value| {
                            if *value <= threshold {
                                left_value
                            } else {
                                right_value
                            }
                        });
                    (residual - predicted).powi(2)
                })
                .sum::<f64>();
            let stump = DecisionStump {
                feature_name: feature_name.clone(),
                threshold,
                left_value,
                right_value,
                missing_value,
            };
            if best
                .as_ref()
                .is_none_or(|(best_error, _)| error < *best_error)
            {
                best = Some((error, stump));
            }
        }
        let Some((_, stump)) = best else {
            break;
        };
        for (row, logit) in rows.iter().zip(&mut logits) {
            let contribution =
                row.features
                    .get(&stump.feature_name)
                    .map_or(stump.missing_value, |value| {
                        if *value <= stump.threshold {
                            stump.left_value
                        } else {
                            stump.right_value
                        }
                    });
            *logit += CONDITIONAL_HAZARD_LEARNING_RATE * contribution;
        }
        stumps.push(stump);
    }
    if stumps.is_empty() {
        bail!("conditional hazard training produced no usable decision stumps")
    }
    Ok(BoostedBinaryModel {
        base_logit,
        learning_rate: CONDITIONAL_HAZARD_LEARNING_RATE,
        stumps,
    })
}

#[allow(clippy::cast_precision_loss)]
fn bounded_mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        (values.iter().sum::<f64>() / values.len() as f64).clamp(-2.0, 2.0)
    }
}

fn logistic(value: f64) -> f64 {
    if value >= 0.0 {
        1.0 / (1.0 + (-value).exp())
    } else {
        let exponential = value.exp();
        exponential / (1.0 + exponential)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct CompetingRiskCounts {
    episodes: u64,
    target_first: u64,
    stop_first: u64,
    neither: u64,
}

#[allow(clippy::too_many_lines)]
fn rebuild_competing_risk_model(
    connection: &Connection,
    learning_root: &Path,
    database: &Path,
) -> Result<()> {
    let artifact_path = learning_root.join("competing-risk-shadow.json");
    let mut statement = connection.prepare(
        "SELECT f.trading_date,f.regime,u.horizon_seconds,u.normalized_distance,
                u.first_touch_seconds,d.first_touch_seconds
         FROM barrier_examples u
         JOIN barrier_examples d
           ON d.forecast_id=u.forecast_id
          AND d.horizon_seconds=u.horizon_seconds
          AND d.normalized_distance=u.normalized_distance
          AND d.side='DOWNSIDE'
         JOIN forecast_examples f
           ON f.forecast_id=u.forecast_id AND f.horizon_seconds=u.horizon_seconds
         WHERE u.side='UPSIDE'
         ORDER BY f.trading_date,u.forecast_id,u.horizon_seconds,u.normalized_distance",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            u32::try_from(row.get::<_, i64>(2)?).unwrap_or_default(),
            row.get::<_, f64>(3)?,
            row.get::<_, Option<f64>>(4)?,
            row.get::<_, Option<f64>>(5)?,
        ))
    })?;
    let mut evidence_dates = BTreeSet::new();
    let mut grouped = BTreeMap::<(String, String, String, u32), CompetingRiskCounts>::new();
    for row in rows {
        let (date, regime, horizon, distance, upside_touch, downside_touch) = row?;
        // The one-second observation stream cannot order equal-time touches. Exclude these
        // interval-ambiguous episodes rather than assigning a fabricated winner.
        if upside_touch
            .zip(downside_touch)
            .is_some_and(|(up, down)| (up - down).abs() <= f64::EPSILON)
        {
            continue;
        }
        evidence_dates.insert(date);
        let distance_key = format!("{distance:.6}");
        for (target_side, target_touch, stop_touch) in [
            ("UPSIDE", upside_touch, downside_touch),
            ("DOWNSIDE", downside_touch, upside_touch),
        ] {
            let counts = grouped
                .entry((
                    regime.clone(),
                    target_side.to_owned(),
                    distance_key.clone(),
                    horizon,
                ))
                .or_default();
            counts.episodes = counts.episodes.saturating_add(1);
            match (target_touch, stop_touch) {
                (Some(target), Some(stop)) if target < stop => {
                    counts.target_first = counts.target_first.saturating_add(1);
                }
                (Some(_) | None, Some(_)) => {
                    counts.stop_first = counts.stop_first.saturating_add(1);
                }
                (Some(_), None) => {
                    counts.target_first = counts.target_first.saturating_add(1);
                }
                (None, None) => counts.neither = counts.neither.saturating_add(1),
            }
        }
    }
    if grouped.is_empty() || evidence_dates.len() < 2 {
        if artifact_path.is_file() {
            fs::remove_file(artifact_path)?;
        }
        return Ok(());
    }
    let bins = grouped
        .into_iter()
        .map(
            |((regime, target_side, distance, horizon_seconds), counts)| -> Result<_> {
                Ok(CompetingRiskBin {
                    regime: parse_market_regime(&regime)?,
                    target_side: if target_side == "UPSIDE" {
                        BarrierSide::Upside
                    } else {
                        BarrierSide::Downside
                    },
                    normalized_distance: distance.parse()?,
                    horizon_seconds,
                    episode_count: counts.episodes,
                    target_first: counts.target_first,
                    stop_first: counts.stop_first,
                    neither: counts.neither,
                })
            },
        )
        .collect::<Result<Vec<_>>>()?;
    let artifact = CompetingRiskModelArtifact {
        schema_version: 1,
        status: "SHADOW".to_owned(),
        authority: COMPETING_RISK_AUTHORITY.to_owned(),
        model_version: "TASTYCAST_COMPETING_RISK_EMPIRICAL_V1".to_owned(),
        generated_at: Utc::now(),
        training_cutoff_date: evidence_dates
            .last()
            .context("competing-risk evidence has no trading date")?
            .clone(),
        evidence_days: u64::try_from(evidence_dates.len())?,
        source_database_sha256: sha256_file(database)?,
        bins,
    };
    atomic_json(&artifact_path, &artifact)
}

fn parse_market_regime(value: &str) -> Result<tasty6_tastycast::MarketRegime> {
    match value {
        "TREND_UP" => Ok(tasty6_tastycast::MarketRegime::TrendUp),
        "TREND_DOWN" => Ok(tasty6_tastycast::MarketRegime::TrendDown),
        "MEAN_REVERTING" => Ok(tasty6_tastycast::MarketRegime::MeanReverting),
        "HIGH_VOLATILITY" => Ok(tasty6_tastycast::MarketRegime::HighVolatility),
        "LOW_VOLATILITY" => Ok(tasty6_tastycast::MarketRegime::LowVolatility),
        "EVENT_SHOCK" => Ok(tasty6_tastycast::MarketRegime::EventShock),
        "CHOP" => Ok(tasty6_tastycast::MarketRegime::Chop),
        _ => bail!("unknown market regime {value}"),
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct RouterSkillAccumulator {
    count: u64,
    analytical_brier: f64,
    empirical_brier: f64,
    conditional_brier: f64,
}

#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
fn rebuild_barrier_router(
    connection: &Connection,
    learning_root: &Path,
    database: &Path,
) -> Result<()> {
    const MINIMUM_SLICE_SAMPLES: u64 = 50;
    const MINIMUM_EVIDENCE_DAYS: usize = 5;
    let artifact_path = learning_root.join("barrier-router-shadow.json");
    let mut statement = connection.prepare(
        "SELECT b.trading_date,f.regime,b.side,b.normalized_distance,b.horizon_seconds,
                b.probability_touch,b.challenger_probability_touch,
                b.conditional_probability_touch,b.touched
         FROM barrier_examples b JOIN forecast_examples f
           ON f.forecast_id=b.forecast_id AND f.horizon_seconds=b.horizon_seconds
         WHERE b.challenger_probability_touch IS NOT NULL
           AND b.conditional_probability_touch IS NOT NULL
         ORDER BY b.trading_date,b.forecast_id,b.horizon_seconds,b.side,b.normalized_distance",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, f64>(3)?,
            u32::try_from(row.get::<_, i64>(4)?).unwrap_or_default(),
            row.get::<_, f64>(5)?,
            row.get::<_, f64>(6)?,
            row.get::<_, f64>(7)?,
            row.get::<_, bool>(8)?,
        ))
    })?;
    let mut dates = BTreeSet::new();
    let mut grouped = BTreeMap::<(String, String, String, u32), RouterSkillAccumulator>::new();
    for row in rows {
        let (date, regime, side, distance, horizon, analytical, empirical, conditional, touched) =
            row?;
        dates.insert(date);
        let actual = f64::from(touched);
        let skill = grouped
            .entry((regime, side, format!("{distance:.6}"), horizon))
            .or_default();
        skill.count = skill.count.saturating_add(1);
        skill.analytical_brier += (analytical - actual).powi(2);
        skill.empirical_brier += (empirical - actual).powi(2);
        skill.conditional_brier += (conditional - actual).powi(2);
    }
    if dates.len() < MINIMUM_EVIDENCE_DAYS {
        if artifact_path.is_file() {
            fs::remove_file(artifact_path)?;
        }
        return Ok(());
    }
    let slices = grouped
        .into_iter()
        .filter(|(_, skill)| skill.count >= MINIMUM_SLICE_SAMPLES)
        .map(
            |((regime, side, distance, horizon_seconds), skill)| -> Result<_> {
                let count = skill.count as f64;
                let scores = [
                    ("ANALYTICAL", skill.analytical_brier / count),
                    ("EMPIRICAL_HAZARD", skill.empirical_brier / count),
                    ("CONDITIONAL_HAZARD", skill.conditional_brier / count),
                ];
                // Inverse-Brier weights are deliberately regularized with a 25% analytical floor.
                // This is a research router; a separate qualification artifact is still required
                // before any routing result can affect compatibility or pruning.
                let mut weights = scores
                    .iter()
                    .map(|(name, score)| ((*name).to_owned(), 1.0 / score.max(1e-6)))
                    .collect::<BTreeMap<_, _>>();
                let raw_total = weights.values().sum::<f64>();
                for value in weights.values_mut() {
                    *value = *value / raw_total * 0.75;
                }
                let analytical = weights.get("ANALYTICAL").copied().unwrap_or_default();
                weights.insert("ANALYTICAL".to_owned(), analytical + 0.25);
                Ok(BarrierRouterSlice {
                    regime: parse_market_regime(&regime)?,
                    side: if side == "UPSIDE" {
                        BarrierSide::Upside
                    } else {
                        BarrierSide::Downside
                    },
                    normalized_distance: distance.parse()?,
                    horizon_seconds,
                    sample_count: skill.count,
                    component_weights: weights,
                })
            },
        )
        .collect::<Result<Vec<_>>>()?;
    if slices.is_empty() {
        if artifact_path.is_file() {
            fs::remove_file(artifact_path)?;
        }
        return Ok(());
    }
    let artifact = BarrierRouterArtifact {
        schema_version: 1,
        status: "SHADOW".to_owned(),
        authority: BARRIER_ROUTER_AUTHORITY.to_owned(),
        router_version: "TASTYCAST_HIERARCHICAL_BARRIER_ROUTER_V1".to_owned(),
        generated_at: Utc::now(),
        training_cutoff_date: dates
            .last()
            .context("barrier router has no evidence date")?
            .clone(),
        evidence_days: u64::try_from(dates.len())?,
        source_database_sha256: sha256_file(database)?,
        slices,
    };
    atomic_json(&artifact_path, &artifact)
}

#[derive(Clone, Debug)]
struct RegressionTrainingRow {
    features: BTreeMap<String, f64>,
    label: f64,
}

fn rebuild_joint_price_iv_model(
    connection: &Connection,
    learning_root: &Path,
    database: &Path,
) -> Result<()> {
    const MINIMUM_ROWS: usize = 100;
    const MINIMUM_DAYS: usize = 5;
    let artifact_path = learning_root.join("joint-price-iv-shadow.json");
    let mut statement = connection.prepare(
        "SELECT trading_date,horizon_seconds,expected_return,realized_return,
                realized_iv_change_points,realized_skew_change,forecast_payload_zstd
         FROM forecast_examples
         WHERE realized_iv_change_points IS NOT NULL AND realized_skew_change IS NOT NULL
         ORDER BY trading_date,decision_timestamp,forecast_id,horizon_seconds",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            u32::try_from(row.get::<_, i64>(1)?).unwrap_or_default(),
            row.get::<_, f64>(2)?,
            row.get::<_, f64>(3)?,
            row.get::<_, f64>(4)?,
            row.get::<_, f64>(5)?,
            row.get::<_, Vec<u8>>(6)?,
        ))
    })?;
    let mut dates = BTreeSet::new();
    let mut horizons = BTreeSet::new();
    let mut iv_rows = Vec::new();
    let mut skew_rows = Vec::new();
    let mut price_returns = Vec::new();
    let mut iv_changes = Vec::new();
    for row in rows {
        let (date, horizon, expected_return, realized_return, iv_change, skew_change, compressed) =
            row?;
        let payload: Value =
            serde_json::from_slice(&zstd::stream::decode_all(compressed.as_slice())?)?;
        let Some(mut features) = market_state_feature_map(&payload) else {
            continue;
        };
        if !features.contains_key("volatility.atm_iv") {
            continue;
        }
        features.insert("forecast.horizon_seconds".to_owned(), f64::from(horizon));
        features.insert("forecast.expected_return".to_owned(), expected_return);
        dates.insert(date);
        horizons.insert(horizon);
        iv_rows.push(RegressionTrainingRow {
            features: features.clone(),
            label: iv_change,
        });
        skew_rows.push(RegressionTrainingRow {
            features,
            label: skew_change,
        });
        price_returns.push(realized_return);
        iv_changes.push(iv_change);
    }
    if iv_rows.len() < MINIMUM_ROWS || dates.len() < MINIMUM_DAYS {
        if artifact_path.is_file() {
            fs::remove_file(artifact_path)?;
        }
        return Ok(());
    }
    let artifact = JointPriceIvModelArtifact {
        schema_version: 1,
        status: "SHADOW".to_owned(),
        authority: JOINT_PRICE_IV_AUTHORITY.to_owned(),
        model_version: "TASTYCAST_JOINT_PRICE_IV_STUMP_V1".to_owned(),
        feature_contract_version: MARKET_STATE_VERSION.to_owned(),
        generated_at: Utc::now(),
        training_cutoff_date: dates
            .last()
            .context("joint price/IV evidence has no trading date")?
            .clone(),
        evidence_days: u64::try_from(dates.len())?,
        source_database_sha256: sha256_file(database)?,
        required_features: vec!["volatility.atm_iv".to_owned()],
        horizons_seconds: horizons.into_iter().collect(),
        iv_change_model: train_boosted_regression(&iv_rows)?,
        skew_change_model: train_boosted_regression(&skew_rows)?,
        price_iv_correlation: pearson_correlation(&price_returns, &iv_changes),
    };
    atomic_json(&artifact_path, &artifact)
}

#[allow(clippy::cast_precision_loss)]
fn train_boosted_regression(rows: &[RegressionTrainingRow]) -> Result<BoostedRegressionModel> {
    let base_value = rows.iter().map(|row| row.label).sum::<f64>() / rows.len() as f64;
    let mut predictions = vec![base_value; rows.len()];
    let feature_names = rows
        .iter()
        .flat_map(|row| row.features.keys().cloned())
        .collect::<BTreeSet<_>>();
    let mut stumps = Vec::new();
    for _ in 0..CONDITIONAL_HAZARD_MAXIMUM_STUMPS {
        let residuals = rows
            .iter()
            .zip(&predictions)
            .map(|(row, prediction)| row.label - prediction)
            .collect::<Vec<_>>();
        let mut best: Option<(f64, DecisionStump)> = None;
        for feature_name in &feature_names {
            let mut observed = rows
                .iter()
                .filter_map(|row| row.features.get(feature_name).copied())
                .collect::<Vec<_>>();
            if observed.len() < 2 {
                continue;
            }
            observed.sort_by(f64::total_cmp);
            let threshold = observed[observed.len() / 2];
            let mut left = Vec::new();
            let mut right = Vec::new();
            let mut missing = Vec::new();
            for (row, residual) in rows.iter().zip(&residuals) {
                match row.features.get(feature_name) {
                    Some(value) if *value <= threshold => left.push(*residual),
                    Some(_) => right.push(*residual),
                    None => missing.push(*residual),
                }
            }
            if left.is_empty() || right.is_empty() {
                continue;
            }
            let left_value = regression_mean(&left);
            let right_value = regression_mean(&right);
            let missing_value = regression_mean(&missing);
            let error = rows
                .iter()
                .zip(&residuals)
                .map(|(row, residual)| {
                    let predicted = row
                        .features
                        .get(feature_name)
                        .map_or(missing_value, |value| {
                            if *value <= threshold {
                                left_value
                            } else {
                                right_value
                            }
                        });
                    (residual - predicted).powi(2)
                })
                .sum::<f64>();
            let stump = DecisionStump {
                feature_name: feature_name.clone(),
                threshold,
                left_value,
                right_value,
                missing_value,
            };
            if best
                .as_ref()
                .is_none_or(|(best_error, _)| error < *best_error)
            {
                best = Some((error, stump));
            }
        }
        let Some((_, stump)) = best else {
            break;
        };
        for (row, prediction) in rows.iter().zip(&mut predictions) {
            let contribution =
                row.features
                    .get(&stump.feature_name)
                    .map_or(stump.missing_value, |value| {
                        if *value <= stump.threshold {
                            stump.left_value
                        } else {
                            stump.right_value
                        }
                    });
            *prediction += CONDITIONAL_HAZARD_LEARNING_RATE * contribution;
        }
        stumps.push(stump);
    }
    if stumps.is_empty() {
        bail!("joint price/IV training produced no usable decision stumps")
    }
    Ok(BoostedRegressionModel {
        base_value,
        learning_rate: CONDITIONAL_HAZARD_LEARNING_RATE,
        stumps,
    })
}

#[allow(clippy::cast_precision_loss)]
fn regression_mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        (values.iter().sum::<f64>() / values.len() as f64).clamp(-10.0, 10.0)
    }
}

#[allow(clippy::cast_precision_loss)]
fn pearson_correlation(left: &[f64], right: &[f64]) -> f64 {
    if left.len() != right.len() || left.len() < 2 {
        return 0.0;
    }
    let left_mean = left.iter().sum::<f64>() / left.len() as f64;
    let right_mean = right.iter().sum::<f64>() / right.len() as f64;
    let covariance = left
        .iter()
        .zip(right)
        .map(|(left, right)| (left - left_mean) * (right - right_mean))
        .sum::<f64>();
    let left_variance = left
        .iter()
        .map(|value| (value - left_mean).powi(2))
        .sum::<f64>();
    let right_variance = right
        .iter()
        .map(|value| (value - right_mean).powi(2))
        .sum::<f64>();
    let denominator = (left_variance * right_variance).sqrt();
    if denominator <= f64::EPSILON {
        0.0
    } else {
        (covariance / denominator).clamp(-1.0, 1.0)
    }
}

#[allow(clippy::cast_precision_loss)]
fn wilson_interval(probability: f64, samples: u64) -> (f64, f64) {
    let n = samples as f64;
    if n <= 0.0 {
        return (0.0, 1.0);
    }
    let z = 1.959_963_984_540_054_f64;
    let denominator = 1.0 + z * z / n;
    let center = (probability + z * z / (2.0 * n)) / denominator;
    let margin =
        z * ((probability * (1.0 - probability) / n + z * z / (4.0 * n * n)).sqrt()) / denominator;
    (
        (center - margin).clamp(0.0, 1.0),
        (center + margin).clamp(0.0, 1.0),
    )
}

fn rebuild_skill_maps(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        "DELETE FROM forecast_skill;
         INSERT INTO forecast_skill(
           horizon_seconds,regime,sample_count,mean_brier,mean_log_loss,
           mean_quantile_loss,mean_crps,p10_p90_coverage,p25_p75_coverage
         )
         SELECT horizon_seconds,regime,COUNT(*),AVG(brier_score),AVG(log_loss),
                AVG(mean_quantile_loss),AVG(approximate_crps),AVG(p10_p90_covered),
                AVG(p25_p75_covered)
         FROM forecast_examples WHERE outcome_timestamp IS NOT NULL
         GROUP BY horizon_seconds,regime;
         DELETE FROM barrier_skill;
         INSERT INTO barrier_skill(
           horizon_seconds,side,normalized_distance,sample_count,
           modeled_touch_probability,realized_touch_rate,mean_brier
         )
         SELECT horizon_seconds,side,normalized_distance,COUNT(*),
                AVG(probability_touch),AVG(touched),AVG(brier_score)
         FROM barrier_examples
         GROUP BY horizon_seconds,side,normalized_distance;
         DELETE FROM compatibility_skill;
         INSERT INTO compatibility_skill(
           structure_kind,objective,sample_count,rejected_count,matured_rejected_count,
           remote_barrier_reached_count,rejected_positive_modeled_ev_count,
           estimated_evaluations_saved
         )
         SELECT structure_kind,objective,COUNT(*),
                SUM(CASE WHEN disposition IN ('SHADOW_REJECT','REJECT') THEN 1 ELSE 0 END),
                SUM(CASE WHEN disposition IN ('SHADOW_REJECT','REJECT')
                          AND realized_touched IS NOT NULL THEN 1 ELSE 0 END),
                SUM(COALESCE(remote_barrier_reached,0)),
                SUM(rejected_positive_modeled_ev),
                SUM(CASE WHEN disposition IN ('SHADOW_REJECT','REJECT') THEN 1 ELSE 0 END)
         FROM compatibility_examples GROUP BY structure_kind,objective;
         DELETE FROM trade_skill;
         INSERT INTO trade_skill(
           structure,sample_count,wins,win_rate,total_pnl_micros,expectancy_micros
         )
         SELECT structure,COUNT(*),SUM(CASE WHEN pnl_micros > 0 THEN 1 ELSE 0 END),
                AVG(CASE WHEN pnl_micros > 0 THEN 1.0 ELSE 0.0 END),SUM(pnl_micros),AVG(pnl_micros)
         FROM trade_examples GROUP BY structure;",
    )?;
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn collect_skill_observations(connection: &Connection) -> Result<Vec<SkillObservation>> {
    let mut statement = connection.prepare(
        "SELECT b.forecast_id,b.trading_date,f.regime,f.decision_timestamp,
                b.horizon_seconds,b.side,b.normalized_distance,b.touched,
                b.first_touch_seconds,b.probability_touch,b.modeled_touch_time_p50_seconds,
                b.challenger_probability_touch,b.challenger_touch_time_p50_seconds,
                b.conditional_probability_touch,b.routed_probability_touch
         FROM barrier_examples b
         JOIN forecast_examples f
           ON f.forecast_id=b.forecast_id AND f.horizon_seconds=b.horizon_seconds",
    )?;
    let mut observations = Vec::new();
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            u32::try_from(row.get::<_, i64>(4)?).unwrap_or_default(),
            row.get::<_, String>(5)?,
            row.get::<_, f64>(6)?,
            row.get::<_, i64>(7)? != 0,
            row.get::<_, Option<f64>>(8)?,
            row.get::<_, f64>(9)?,
            row.get::<_, Option<f64>>(10)?,
            row.get::<_, Option<f64>>(11)?,
            row.get::<_, Option<f64>>(12)?,
            row.get::<_, Option<f64>>(13)?,
            row.get::<_, Option<f64>>(14)?,
        ))
    })?;
    for row in rows {
        let (
            forecast_id,
            trading_date,
            regime,
            decision_timestamp,
            horizon_seconds,
            side,
            normalized_distance,
            touched,
            first_touch_seconds,
            analytical,
            analytical_touch,
            empirical,
            empirical_touch,
            conditional,
            routed,
        ) = row?;
        let outcome = if touched { 1.0 } else { 0.0 };
        let session_phase = market_session_phase(&decision_timestamp);
        let mut push = |model_id: &str, probability: Option<f64>, touch_time: Option<f64>| {
            let Some(probability) = probability else {
                return;
            };
            observations.push(SkillObservation {
                forecast_id: forecast_id.clone(),
                model_id: model_id.to_owned(),
                trading_date: trading_date.clone(),
                horizon_seconds,
                regime: regime.clone(),
                side: side.clone(),
                normalized_distance,
                session_phase: session_phase.clone(),
                probability,
                outcome,
                predicted_touch_time_seconds: touch_time,
                realized_touch_time_seconds: first_touch_seconds,
            });
        };
        push("A0", Some(analytical), analytical_touch);
        push("A1", empirical, empirical_touch);
        push("A2", conditional, None);
        push("A3", routed, None);
    }
    observations.extend(collect_competing_risk_observations(connection)?);
    observations.extend(collect_joint_iv_observations(connection)?);
    observations.extend(collect_extra_model_barrier_observations(connection)?);
    Ok(observations)
}

fn collect_competing_risk_observations(connection: &Connection) -> Result<Vec<SkillObservation>> {
    let mut statement = connection.prepare(
        "SELECT u.forecast_id,u.trading_date,f.regime,f.decision_timestamp,u.horizon_seconds,
                u.normalized_distance,u.first_touch_seconds,d.first_touch_seconds,
                m.probability_target_first,f.forecast_payload_zstd
         FROM barrier_examples u
         JOIN barrier_examples d
           ON d.forecast_id=u.forecast_id
          AND d.horizon_seconds=u.horizon_seconds
          AND d.normalized_distance=u.normalized_distance
          AND d.side='DOWNSIDE'
         JOIN forecast_examples f
           ON f.forecast_id=u.forecast_id AND f.horizon_seconds=u.horizon_seconds
         LEFT JOIN model_forecast_examples m
           ON m.parent_forecast_id=u.forecast_id
          AND m.model_id='A4'
          AND m.horizon_seconds=u.horizon_seconds
         WHERE u.side='UPSIDE' AND ABS(u.normalized_distance - 1.0) <= 1e-9",
    )?;
    let mut observations = Vec::new();
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            u32::try_from(row.get::<_, i64>(4)?).unwrap_or_default(),
            row.get::<_, f64>(5)?,
            row.get::<_, Option<f64>>(6)?,
            row.get::<_, Option<f64>>(7)?,
            row.get::<_, Option<f64>>(8)?,
            row.get::<_, Vec<u8>>(9)?,
        ))
    })?;
    for row in rows {
        let (
            forecast_id,
            trading_date,
            regime,
            decision_timestamp,
            horizon_seconds,
            normalized_distance,
            upside_touch,
            downside_touch,
            stored_probability,
            payload,
        ) = row?;
        let Some(outcome) = competing_risk_target_first_outcome(upside_touch, downside_touch)
        else {
            continue;
        };
        let probability = stored_probability
            .or_else(|| competing_risk_probability_from_payload(&payload, horizon_seconds));
        let Some(probability) = probability.filter(|value| value.is_finite()) else {
            continue;
        };
        observations.push(SkillObservation {
            forecast_id,
            model_id: "A4".to_owned(),
            trading_date,
            horizon_seconds,
            regime,
            side: "UPSIDE".to_owned(),
            normalized_distance,
            session_phase: market_session_phase(&decision_timestamp),
            probability,
            outcome,
            predicted_touch_time_seconds: None,
            realized_touch_time_seconds: upside_touch,
        });
    }
    Ok(observations)
}

fn collect_joint_iv_observations(connection: &Connection) -> Result<Vec<SkillObservation>> {
    let mut statement = connection.prepare(
        "SELECT f.forecast_id,f.trading_date,f.regime,f.decision_timestamp,f.horizon_seconds,
                f.realized_iv_change_points,m.predicted_iv_change_points,f.forecast_payload_zstd
         FROM forecast_examples f
         LEFT JOIN model_forecast_examples m
           ON m.parent_forecast_id=f.forecast_id
          AND m.model_id='A5'
          AND m.horizon_seconds=f.horizon_seconds
         WHERE f.realized_iv_change_points IS NOT NULL",
    )?;
    let mut observations = Vec::new();
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            u32::try_from(row.get::<_, i64>(4)?).unwrap_or_default(),
            row.get::<_, f64>(5)?,
            row.get::<_, Option<f64>>(6)?,
            row.get::<_, Vec<u8>>(7)?,
        ))
    })?;
    for row in rows {
        let (
            forecast_id,
            trading_date,
            regime,
            decision_timestamp,
            horizon_seconds,
            realized,
            stored_prediction,
            payload,
        ) = row?;
        let predicted =
            stored_prediction.or_else(|| iv_change_from_payload(&payload, horizon_seconds));
        let Some(predicted) = predicted.filter(|value| value.is_finite()) else {
            continue;
        };
        observations.push(SkillObservation {
            forecast_id,
            model_id: "A5".to_owned(),
            trading_date,
            horizon_seconds,
            regime,
            side: "IV_CHANGE".to_owned(),
            normalized_distance: 0.0,
            session_phase: market_session_phase(&decision_timestamp),
            probability: iv_direction_probability(predicted),
            outcome: if realized > 0.0 { 1.0 } else { 0.0 },
            predicted_touch_time_seconds: None,
            realized_touch_time_seconds: None,
        });
    }
    Ok(observations)
}

#[allow(clippy::too_many_lines)]
fn collect_extra_model_barrier_observations(
    connection: &Connection,
) -> Result<Vec<SkillObservation>> {
    let mut labels = BTreeMap::<(String, u32, String, String), (bool, Option<f64>)>::new();
    let mut meta = BTreeMap::<(String, u32), (String, String, String)>::new();
    {
        let mut statement = connection.prepare(
            "SELECT b.forecast_id,b.horizon_seconds,b.side,b.normalized_distance,b.touched,
                    b.first_touch_seconds,f.trading_date,f.regime,f.decision_timestamp
             FROM barrier_examples b
             JOIN forecast_examples f
               ON f.forecast_id=b.forecast_id AND f.horizon_seconds=b.horizon_seconds",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                u32::try_from(row.get::<_, i64>(1)?).unwrap_or_default(),
                row.get::<_, String>(2)?,
                row.get::<_, f64>(3)?,
                row.get::<_, i64>(4)? != 0,
                row.get::<_, Option<f64>>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
            ))
        })?;
        for row in rows {
            let (
                forecast_id,
                horizon,
                side,
                distance,
                touched,
                first_touch,
                trading_date,
                regime,
                decision_timestamp,
            ) = row?;
            labels.insert(
                (forecast_id.clone(), horizon, side, format!("{distance:.1}")),
                (touched, first_touch),
            );
            meta.entry((forecast_id, horizon)).or_insert((
                trading_date,
                regime,
                decision_timestamp,
            ));
        }
    }
    let mut statement = connection.prepare(
        "SELECT parent_forecast_id,model_id,horizon_seconds,payload_zstd
         FROM model_forecast_examples
         WHERE model_status='AVAILABLE'
           AND model_id NOT IN ('A0','A1','A2','A3','A4','A5')",
    )?;
    let mut observations = Vec::new();
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            u32::try_from(row.get::<_, i64>(2)?).unwrap_or_default(),
            row.get::<_, Vec<u8>>(3)?,
        ))
    })?;
    for row in rows {
        let (parent_forecast_id, model_id, horizon_seconds, payload) = row?;
        let Ok(bytes) = zstd::stream::decode_all(payload.as_slice()) else {
            continue;
        };
        let Ok(forecast) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        let Some(points) = forecast
            .get("raw")
            .and_then(|raw| raw.get("barrierSurface"))
            .and_then(|surface| surface.get("points"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        let Some((trading_date, regime, decision_timestamp)) =
            meta.get(&(parent_forecast_id.clone(), horizon_seconds))
        else {
            continue;
        };
        for point in points {
            let Some(side) = point.get("side").and_then(Value::as_str) else {
                continue;
            };
            let Some(distance) = point.get("normalizedDistance").and_then(Value::as_f64) else {
                continue;
            };
            let Some(probability) = point.get("probabilityTouch").and_then(Value::as_f64) else {
                continue;
            };
            let Some((touched, first_touch)) = labels.get(&(
                parent_forecast_id.clone(),
                horizon_seconds,
                side.to_owned(),
                format!("{distance:.1}"),
            )) else {
                continue;
            };
            observations.push(SkillObservation {
                forecast_id: parent_forecast_id.clone(),
                model_id: model_id.clone(),
                trading_date: trading_date.clone(),
                horizon_seconds,
                regime: regime.clone(),
                side: side.to_owned(),
                normalized_distance: distance,
                session_phase: market_session_phase(decision_timestamp),
                probability,
                outcome: if *touched { 1.0 } else { 0.0 },
                predicted_touch_time_seconds: point
                    .get("touchTimeP50Seconds")
                    .and_then(Value::as_f64),
                realized_touch_time_seconds: *first_touch,
            });
        }
    }
    Ok(observations)
}

fn competing_risk_target_first_outcome(
    target_touch: Option<f64>,
    stop_touch: Option<f64>,
) -> Option<f64> {
    if target_touch
        .zip(stop_touch)
        .is_some_and(|(target, stop)| (target - stop).abs() <= f64::EPSILON)
    {
        return None;
    }
    Some(match (target_touch, stop_touch) {
        (Some(target), Some(stop)) if target < stop => 1.0,
        (Some(_), None) => 1.0,
        _ => 0.0,
    })
}

fn iv_direction_probability(predicted: f64) -> f64 {
    if predicted.abs() < 1e-9 {
        0.5
    } else if predicted > 0.0 {
        1.0
    } else {
        0.0
    }
}

fn competing_risk_probability_from_payload(payload: &[u8], horizon_seconds: u32) -> Option<f64> {
    let forecast: Value = serde_json::from_slice(&zstd::stream::decode_all(payload).ok()?).ok()?;
    forecast
        .get("competingRisks")
        .and_then(Value::as_array)
        .and_then(|risks| {
            risks.iter().find(|risk| {
                risk.get("horizonSeconds").and_then(Value::as_u64)
                    == Some(u64::from(horizon_seconds))
                    && risk.get("targetSide").and_then(Value::as_str) == Some("UPSIDE")
                    && risk
                        .get("normalizedDistance")
                        .and_then(Value::as_f64)
                        .is_some_and(|distance| (distance - 1.0).abs() <= 1e-9)
            })
        })
        .and_then(|risk| risk.get("probabilityTargetFirst"))
        .and_then(Value::as_f64)
}

fn iv_change_from_payload(payload: &[u8], horizon_seconds: u32) -> Option<f64> {
    let forecast: Value = serde_json::from_slice(&zstd::stream::decode_all(payload).ok()?).ok()?;
    forecast
        .get("jointPriceIv")
        .and_then(Value::as_array)
        .and_then(|items| {
            items.iter().find(|item| {
                item.get("horizonSeconds").and_then(Value::as_u64)
                    == Some(u64::from(horizon_seconds))
            })
        })
        .and_then(|item| item.get("expectedIvChangePoints"))
        .and_then(Value::as_f64)
}

fn rebuild_skill_matrix_v4(connection: &Connection) -> Result<()> {
    let observations = collect_skill_observations(connection)?;
    let cells = build_skill_matrix(&observations);
    let pairs = build_residual_correlation(&observations);
    connection
        .execute_batch("DELETE FROM skill_matrix_v4; DELETE FROM residual_correlation_v4;")?;
    for cell in &cells {
        connection.execute(
            "INSERT INTO skill_matrix_v4(
               model_id,hierarchy_level,horizon_seconds,regime,side,distance_label,
               session_phase,sample_count,unique_days,mean_brier,mean_log_loss,
               calibration_error,touch_time_mae_seconds,best_incumbent_model_id,
               brier_skill_vs_best_incumbent,brier_delta_vs_best_ci95_lower,
               brier_delta_vs_best_ci95_upper,status
             ) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![
                cell.model_id,
                enum_sql(&cell.hierarchy_level)?,
                i64::from(cell.horizon_seconds.unwrap_or(0)),
                cell.regime.clone().unwrap_or_default(),
                cell.side.clone().unwrap_or_default(),
                cell.normalized_distance
                    .map(|value| format!("{value:.1}"))
                    .unwrap_or_default(),
                cell.session_phase.clone().unwrap_or_default(),
                i64::try_from(cell.sample_count).unwrap_or(i64::MAX),
                i64::try_from(cell.unique_days).unwrap_or(i64::MAX),
                cell.mean_brier,
                cell.mean_log_loss,
                cell.calibration_error,
                cell.touch_time_mae_seconds,
                cell.best_incumbent_model_id,
                cell.brier_skill_vs_best_incumbent,
                cell.brier_delta_vs_best_ci95_lower,
                cell.brier_delta_vs_best_ci95_upper,
                enum_sql(&cell.status)?,
            ],
        )?;
    }
    for pair in &pairs {
        connection.execute(
            "INSERT INTO residual_correlation_v4(
               model_id_left,model_id_right,sample_count,unique_days,residual_correlation
             ) VALUES(?,?,?,?,?)",
            params![
                pair.model_id_left,
                pair.model_id_right,
                i64::try_from(pair.sample_count).unwrap_or(i64::MAX),
                i64::try_from(pair.unique_days).unwrap_or(i64::MAX),
                pair.residual_correlation,
            ],
        )?;
    }
    Ok(())
}

fn publish_v4_skill_artifacts(connection: &Connection, learning_root: &Path) -> Result<()> {
    let observations = collect_skill_observations(connection)?;
    let cutoff = observations
        .iter()
        .map(|item| item.trading_date.as_str())
        .max()
        .unwrap_or("1970-01-01")
        .to_owned();
    let generated_at = Utc::now();
    let matrix = skill_matrix_artifact(
        build_skill_matrix(&observations),
        cutoff.clone(),
        generated_at,
    );
    let residuals = residual_correlation_artifact(
        build_residual_correlation(&observations),
        cutoff,
        generated_at,
    );
    atomic_json(&learning_root.join("skill-matrix-v4.json"), &matrix)?;
    atomic_json(
        &learning_root.join("residual-correlation-v4.json"),
        &residuals,
    )?;
    Ok(())
}

fn publish_v4_campaign_state(
    connection: &Connection,
    learning_root: &Path,
    manifest_path: Option<&Path>,
) -> Result<()> {
    let Some(path) = manifest_path else {
        return Ok(());
    };
    if learning_root
        .join("forecast-compatibility-activation.json")
        .exists()
    {
        bail!("V4 campaign evaluation refuses to run while a compatibility activation exists")
    }
    let identity = parse_v4_campaign_manifest(&fs::read(path)?)?;
    let observations = collect_skill_observations(connection)?;
    let cells = build_skill_matrix(&observations);
    let residuals = build_residual_correlation(&observations);
    let evaluation = evaluate_v4_campaign(
        &identity,
        &observations,
        &cells,
        &residuals,
        &campaign_safety_snapshot(connection)?,
        &CampaignComplexitySnapshot {
            latency_ms: None,
            rss_bytes: None,
        },
    );
    let Ok(state) = campaign_state_from_evaluation(&identity, evaluation, Utc::now()) else {
        return Ok(());
    };
    if state.authority != V4_CAMPAIGN_STATE_AUTHORITY
        || state.live_trading_authority != "NONE"
        || matches!(
            state.assigned_lifecycle,
            tasty6_tastycast::v4_campaign::CampaignLifecycle::SoftAuthority
                | tasty6_tastycast::v4_campaign::CampaignLifecycle::HardAuthority
        )
    {
        bail!("V4 campaign state attempted to claim promotion or live authority")
    }
    atomic_json(&learning_root.join("campaign-state-v4.json"), &state)?;
    Ok(())
}

#[allow(clippy::cast_precision_loss)]
fn campaign_safety_snapshot(connection: &Connection) -> Result<CampaignSafetySnapshot> {
    let (matured, reached): (i64, i64) = connection.query_row(
        "SELECT
            SUM(CASE WHEN disposition IN ('SHADOW_REJECT','REJECT')
                      AND realized_touched IS NOT NULL THEN 1 ELSE 0 END),
            SUM(COALESCE(remote_barrier_reached,0))
         FROM compatibility_examples",
        [],
        |row| {
            Ok((
                row.get::<_, Option<i64>>(0)?.unwrap_or_default(),
                row.get::<_, Option<i64>>(1)?.unwrap_or_default(),
            ))
        },
    )?;
    let (completed, wins): (i64, i64) = connection.query_row(
        "SELECT COUNT(*), SUM(CASE WHEN pnl_micros > 0 THEN 1 ELSE 0 END)
         FROM counterfactual_trade_examples WHERE result != 'CENSORED'",
        [],
        |row| {
            Ok((
                row.get::<_, Option<i64>>(0)?.unwrap_or_default(),
                row.get::<_, Option<i64>>(1)?.unwrap_or_default(),
            ))
        },
    )?;
    Ok(CampaignSafetySnapshot {
        false_touch_prune_rate: (matured > 0).then(|| reached as f64 / matured as f64),
        realized_false_economic_prune_rate: (completed > 0).then(|| wins as f64 / completed as f64),
    })
}

fn enum_sql<T: serde::Serialize>(value: &T) -> Result<String> {
    serde_json::to_value(value)?
        .as_str()
        .map(str::to_owned)
        .context("enum did not serialize as a string")
}

#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
fn strike_model_evidence_report(
    connection: &Connection,
    campaign: &StrikeCampaignIdentity,
) -> Result<Value> {
    let mut statement = connection.prepare(
        "SELECT b.trading_date,f.symbol,f.regime,f.decision_timestamp,
                b.horizon_seconds,b.side,b.normalized_distance,b.probability_touch,
                b.challenger_probability_touch,b.touched,b.first_touch_seconds,
                b.modeled_touch_time_p50_seconds,b.challenger_touch_time_p50_seconds
         FROM barrier_examples b
         JOIN forecast_examples f
           ON f.forecast_id=b.forecast_id AND f.horizon_seconds=b.horizon_seconds
         WHERE b.challenger_probability_touch IS NOT NULL
         ORDER BY b.trading_date,f.symbol,b.horizon_seconds,b.side,b.normalized_distance",
    )?;
    let rows = statement
        .query_map([], |row| {
            let timestamp = row.get::<_, String>(3)?;
            Ok(StrikeEvidenceRow {
                trading_date: row.get(0)?,
                symbol: row.get(1)?,
                regime: row.get(2)?,
                time_bucket: market_session_phase(&timestamp),
                horizon_seconds: u32::try_from(row.get::<_, i64>(4)?).unwrap_or_default(),
                side: row.get(5)?,
                distance_label: format!("{:.1}σ", row.get::<_, f64>(6)?),
                analytical_probability: row.get(7)?,
                challenger_probability: row.get(8)?,
                touched: row.get::<_, i64>(9)? != 0,
                first_touch_seconds: row.get(10)?,
                analytical_touch_time_p50_seconds: row.get(11)?,
                challenger_touch_time_p50_seconds: row.get(12)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let overall = (!rows.is_empty()).then(|| comparison_for("ALL", &rows));
    let evidence_days = u64::try_from(
        rows.iter()
            .map(|row| row.trading_date.as_str())
            .collect::<BTreeSet<_>>()
            .len(),
    )?;
    let by_distance = segmented_comparisons(&rows, |row| row.distance_label.clone());
    let by_horizon = segmented_comparisons(&rows, |row| format!("{}s", row.horizon_seconds));
    let by_side = segmented_comparisons(&rows, |row| row.side.clone());
    let by_regime = segmented_comparisons(&rows, |row| row.regime.clone());
    let by_symbol = segmented_comparisons(&rows, |row| row.symbol.clone());
    let by_time = segmented_comparisons(&rows, |row| row.time_bucket.clone());
    let (analytical_grid_brier, challenger_grid_brier) = grid_macro_brier_scores(&rows);
    let (analytical_time_brier, challenger_time_brier) = time_integrated_brier_scores(&rows);

    let (compatibility_samples, rejected, matured, false_prunes, positive_ev, saved, compute_micros):
        (i64, i64, i64, i64, i64, i64, i64) = connection.query_row(
        "SELECT COUNT(*),
                SUM(CASE WHEN disposition IN ('SHADOW_REJECT','REJECT') AND structure_kind NOT IN ('LONG_CALL','LONG_PUT') THEN 1 ELSE 0 END),
                SUM(CASE WHEN disposition IN ('SHADOW_REJECT','REJECT') AND structure_kind NOT IN ('LONG_CALL','LONG_PUT') AND realized_touched IS NOT NULL THEN 1 ELSE 0 END),
                SUM(COALESCE(remote_barrier_reached,0)),
                SUM(rejected_positive_modeled_ev),
                SUM(CASE WHEN estimated_compute_saved_micros > 0 THEN 1 ELSE 0 END),
                SUM(estimated_compute_saved_micros)
         FROM compatibility_examples",
        [],
        |row| {
            Ok((
                row.get(0)?,
                row.get::<_, Option<i64>>(1)?.unwrap_or_default(),
                row.get::<_, Option<i64>>(2)?.unwrap_or_default(),
                row.get::<_, Option<i64>>(3)?.unwrap_or_default(),
                row.get::<_, Option<i64>>(4)?.unwrap_or_default(),
                row.get::<_, Option<i64>>(5)?.unwrap_or_default(),
                row.get::<_, Option<i64>>(6)?.unwrap_or_default(),
            ))
        },
    )?;
    let hierarchy = hierarchy_score_buckets(connection)?;
    let (counterfactual_completed, counterfactual_wins, counterfactual_total_pnl): (i64, i64, i64) =
        connection.query_row(
            "SELECT COUNT(*),
                SUM(CASE WHEN pnl_micros > 0 THEN 1 ELSE 0 END),
                SUM(pnl_micros)
         FROM counterfactual_trade_examples WHERE result != 'CENSORED'",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, Option<i64>>(1)?.unwrap_or_default(),
                    row.get::<_, Option<i64>>(2)?.unwrap_or_default(),
                ))
            },
        )?;
    let counterfactual_censored = connection.query_row::<i64, _, _>(
        "SELECT COUNT(*) FROM counterfactual_trade_examples WHERE result='CENSORED'",
        [],
        |row| row.get(0),
    )?;
    let challenger_improves = overall.as_ref().is_some_and(|metric| {
        metric.brier_skill_score.is_some_and(|skill| skill >= 0.03)
            && metric
                .brier_delta_ci95_upper
                .is_some_and(|upper| upper < 0.0)
            && match (
                metric.analytical_touch_time_mae_seconds,
                metric.challenger_touch_time_mae_seconds,
            ) {
                (Some(control), Some(challenger)) => challenger <= control * 1.05,
                _ => true,
            }
    });
    Ok(json!({
        "schemaVersion": 1,
        "status": "V3_1_SHADOW_EVIDENCE",
        "authority": "NO_PROMOTION_AUTHORITY",
        "campaignId": campaign.manifest.campaign_id.as_str(),
        "campaignManifestSha256": campaign.sha256.as_str(),
        "campaignStartDate": campaign.manifest.start_date.as_str(),
        "generatedAt": Utc::now(),
        "throughTradingDate": rows.last().map(|row| row.trading_date.as_str()),
        "evidenceDays": evidence_days,
        "minimumReviewDays": campaign.manifest.primary_review_day,
        "challengerSamples": rows.len(),
        "comparison": {
            "overall": overall,
            "byDistance": by_distance,
            "byHorizon": by_horizon,
            "bySide": by_side,
            "byRegime": by_regime,
            "bySymbol": by_symbol,
            "bySessionPhase": by_time,
        },
        "gridMacroBrier": {
            "analytical": analytical_grid_brier,
            "challenger": challenger_grid_brier,
        },
        "timeIntegratedBrier": {
            "analytical": analytical_time_brier,
            "challenger": challenger_time_brier,
        },
        "qualification": {
            "eligibleForCalibrationReview": evidence_days == campaign.manifest.primary_review_day && challenger_improves,
            "reviewWindowStatus": if campaign.manifest.interim_review_days.contains(&evidence_days) {
                "DESCRIPTIVE_INTERIM_NO_PROMOTION_AUTHORITY"
            } else if evidence_days < campaign.manifest.primary_review_day {
                "ACCUMULATING"
            } else if evidence_days == campaign.manifest.primary_review_day {
                "PRIMARY_REVIEW"
            } else {
                "PRIMARY_REVIEW_WINDOW_CLOSED"
            },
            "interimReviewDays": &campaign.manifest.interim_review_days,
            "primaryReviewDay": campaign.manifest.primary_review_day,
            "requiredBrierSkillScore": campaign.manifest.minimum_skill,
            "dayBlockBootstrapReplicates": campaign.manifest.bootstrap_replicates,
            "alpha": campaign.manifest.alpha,
            "confidenceRule": "UPPER_95_PERCENT_DELTA_BELOW_ZERO",
            "touchTimeMaeTolerance": campaign.manifest.touch_time_tolerance,
            "note": "Interim looks are descriptive. Only the frozen primary checkpoint can become review eligible, and evidence cannot create a gate activation."
        },
        "pruning": {
            "compatibilitySamples": compatibility_samples,
            "rejectedCandidates": rejected,
            "maturedRejectedCandidates": matured,
            "falseTouchPrunes": false_prunes,
            "falseTouchPruneRate": ratio_i64(false_prunes, matured),
            "rejectedPositiveModeledEv": positive_ev,
            "rejectedPositiveModeledEvRate": ratio_i64(positive_ev, rejected),
            "realizedCounterfactualTrades": counterfactual_completed,
            "censoredCounterfactualTrades": counterfactual_censored,
            "realizedProfitableCounterfactuals": counterfactual_wins,
            "realizedFalseEconomicPruneRate": ratio_i64(counterfactual_wins, counterfactual_completed),
            "realizedCounterfactualPnlMicros": counterfactual_total_pnl,
            "counterfactualAuthority": "BOUNDED_STRATIFIED_HASH_SAMPLE_RESEARCH_ONLY",
            "samplingPolicyVersion": campaign.manifest.sampling_policy_version.as_str(),
            "thinningPolicyVersion": campaign.manifest.thinning_policy_version.as_str(),
            "estimatedScenarioEvaluationsSaved": saved,
            "estimatedComputeSavedMicros": compute_micros,
            "estimateAuthority": "COUNTERFACTUAL_FROM_OBSERVED_PER_CANDIDATE_COST"
        },
        "hierarchyScoreBuckets": hierarchy,
    }))
}

#[allow(clippy::cast_precision_loss)]
fn grid_macro_brier_scores(rows: &[StrikeEvidenceRow]) -> (Option<f64>, Option<f64>) {
    let mut groups = BTreeMap::<String, (f64, f64, u64)>::new();
    for row in rows {
        let outcome = if row.touched { 1.0 } else { 0.0 };
        let aggregate = groups
            .entry(format!(
                "{}/{}/{}",
                row.horizon_seconds, row.side, row.distance_label
            ))
            .or_default();
        aggregate.0 += (row.analytical_probability - outcome).powi(2);
        aggregate.1 += (row.challenger_probability - outcome).powi(2);
        aggregate.2 = aggregate.2.saturating_add(1);
    }
    if groups.is_empty() {
        return (None, None);
    }
    let count = groups.len() as f64;
    (
        Some(
            groups
                .values()
                .map(|(analytical, _, samples)| analytical / (*samples).max(1) as f64)
                .sum::<f64>()
                / count,
        ),
        Some(
            groups
                .values()
                .map(|(_, challenger, samples)| challenger / (*samples).max(1) as f64)
                .sum::<f64>()
                / count,
        ),
    )
}

#[allow(clippy::cast_precision_loss)]
fn time_integrated_brier_scores(rows: &[StrikeEvidenceRow]) -> (Option<f64>, Option<f64>) {
    let mut horizons = BTreeMap::<u32, (f64, f64, u64)>::new();
    for row in rows {
        let outcome = if row.touched { 1.0 } else { 0.0 };
        let aggregate = horizons.entry(row.horizon_seconds).or_default();
        aggregate.0 += (row.analytical_probability - outcome).powi(2);
        aggregate.1 += (row.challenger_probability - outcome).powi(2);
        aggregate.2 = aggregate.2.saturating_add(1);
    }
    let maximum_horizon = horizons.keys().next_back().copied().unwrap_or_default();
    if maximum_horizon == 0 {
        return (None, None);
    }
    let mut prior_horizon = 0_u32;
    let mut analytical_area = 0.0;
    let mut challenger_area = 0.0;
    for (horizon, (analytical, challenger, samples)) in horizons {
        let interval = f64::from(horizon.saturating_sub(prior_horizon));
        let samples = samples.max(1) as f64;
        analytical_area += analytical / samples * interval;
        challenger_area += challenger / samples * interval;
        prior_horizon = horizon;
    }
    let scale = f64::from(maximum_horizon);
    (Some(analytical_area / scale), Some(challenger_area / scale))
}

fn market_session_phase(timestamp: &str) -> String {
    let Ok(value) = DateTime::parse_from_rfc3339(timestamp) else {
        return "UNKNOWN_SESSION_PHASE".to_owned();
    };
    let value = value.with_timezone(&Utc);
    let date = value.date_naive();
    let utc_minutes = i32::try_from(value.hour() * 60 + value.minute()).unwrap_or_default();
    let eastern_minutes =
        (utc_minutes + eastern_utc_offset_hours(date).saturating_mul(60)).rem_euclid(1_440);
    match eastern_minutes {
        ..570 => "PREMARKET",
        570..585 => "OPEN_0_15",
        585..600 => "OPEN_15_30",
        600..630 => "OPEN_30_60",
        630..690 => "MORNING_60_120",
        690..810 => "MIDDAY",
        810..900 => "AFTERNOON",
        900..960 => "POWER_HOUR",
        _ => "AFTER_HOURS",
    }
    .to_owned()
}

fn eastern_utc_offset_hours(date: NaiveDate) -> i32 {
    let second_sunday_march = nth_sunday(date.year(), 3, 2);
    let first_sunday_november = nth_sunday(date.year(), 11, 1);
    if date >= second_sunday_march && date < first_sunday_november {
        -4
    } else {
        -5
    }
}

fn nth_sunday(year: i32, month: u32, occurrence: u32) -> NaiveDate {
    let first = NaiveDate::from_ymd_opt(year, month, 1).expect("valid calendar month");
    let days_until_sunday = (7 - first.weekday().num_days_from_sunday()) % 7;
    let day = 1 + days_until_sunday + 7 * occurrence.saturating_sub(1);
    NaiveDate::from_ymd_opt(year, month, day).expect("valid US DST transition")
}

fn segmented_comparisons(
    rows: &[StrikeEvidenceRow],
    key: impl Fn(&StrikeEvidenceRow) -> String,
) -> Vec<StrikeModelComparison> {
    let mut groups = BTreeMap::<String, Vec<StrikeEvidenceRow>>::new();
    for row in rows {
        groups.entry(key(row)).or_default().push(row.clone());
    }
    groups
        .into_iter()
        .map(|(segment, rows)| comparison_for(&segment, &rows))
        .collect()
}

#[allow(clippy::cast_precision_loss)]
fn comparison_for(segment: &str, rows: &[StrikeEvidenceRow]) -> StrikeModelComparison {
    let samples = u64::try_from(rows.len()).unwrap_or(u64::MAX);
    let mut analytical_loss = 0.0;
    let mut challenger_loss = 0.0;
    let mut analytical_touch_error = 0.0;
    let mut challenger_touch_error = 0.0;
    let mut analytical_touch_samples = 0_u64;
    let mut challenger_touch_samples = 0_u64;
    for row in rows {
        let outcome = if row.touched { 1.0 } else { 0.0 };
        analytical_loss += (row.analytical_probability - outcome).powi(2);
        challenger_loss += (row.challenger_probability - outcome).powi(2);
        if let Some((actual, predicted)) = row
            .first_touch_seconds
            .zip(row.analytical_touch_time_p50_seconds)
        {
            analytical_touch_error += (actual - predicted).abs();
            analytical_touch_samples = analytical_touch_samples.saturating_add(1);
        }
        if let Some((actual, predicted)) = row
            .first_touch_seconds
            .zip(row.challenger_touch_time_p50_seconds)
        {
            challenger_touch_error += (actual - predicted).abs();
            challenger_touch_samples = challenger_touch_samples.saturating_add(1);
        }
    }
    let analytical_brier = analytical_loss / samples.max(1) as f64;
    let challenger_brier = challenger_loss / samples.max(1) as f64;
    let (ci_lower, ci_upper) = day_block_bootstrap_delta(rows, 2_000);
    let evidence_days = u64::try_from(
        rows.iter()
            .map(|row| row.trading_date.as_str())
            .collect::<BTreeSet<_>>()
            .len(),
    )
    .unwrap_or(u64::MAX);
    StrikeModelComparison {
        segment: segment.to_owned(),
        samples,
        evidence_days,
        evidence_status: segment_evidence_status(evidence_days),
        analytical_brier,
        challenger_brier,
        brier_skill_score: (analytical_brier > f64::EPSILON)
            .then(|| 1.0 - challenger_brier / analytical_brier),
        brier_delta: challenger_brier - analytical_brier,
        brier_delta_ci95_lower: ci_lower,
        brier_delta_ci95_upper: ci_upper,
        analytical_touch_time_mae_seconds: (analytical_touch_samples > 0)
            .then(|| analytical_touch_error / analytical_touch_samples as f64),
        challenger_touch_time_mae_seconds: (challenger_touch_samples > 0)
            .then(|| challenger_touch_error / challenger_touch_samples as f64),
    }
}

fn segment_evidence_status(evidence_days: u64) -> &'static str {
    match evidence_days {
        0..=4 => "INSUFFICIENT",
        5..=9 => "WARMING",
        _ => "REVIEWABLE",
    }
}

#[allow(clippy::cast_precision_loss)]
fn day_block_bootstrap_delta(
    rows: &[StrikeEvidenceRow],
    replicates: usize,
) -> (Option<f64>, Option<f64>) {
    let mut days = BTreeMap::<&str, (f64, u64)>::new();
    for row in rows {
        let outcome = if row.touched { 1.0 } else { 0.0 };
        let delta = (row.challenger_probability - outcome).powi(2)
            - (row.analytical_probability - outcome).powi(2);
        let aggregate = days.entry(&row.trading_date).or_default();
        aggregate.0 += delta;
        aggregate.1 = aggregate.1.saturating_add(1);
    }
    let blocks = days.into_values().collect::<Vec<_>>();
    if blocks.len() < 2 || replicates == 0 {
        return (None, None);
    }
    let mut state = 0x6a09_e667_f3bc_c909_u64;
    let mut deltas = Vec::with_capacity(replicates);
    for _ in 0..replicates {
        let mut delta_sum = 0.0;
        let mut samples = 0_u64;
        for _ in 0..blocks.len() {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let index = usize::try_from(state >> 32).unwrap_or_default() % blocks.len();
            delta_sum += blocks[index].0;
            samples = samples.saturating_add(blocks[index].1);
        }
        deltas.push(delta_sum / samples.max(1) as f64);
    }
    deltas.sort_by(f64::total_cmp);
    (quantile_f64(&deltas, 0.025), quantile_f64(&deltas, 0.975))
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn quantile_f64(values: &[f64], quantile: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let index = ((values.len() - 1) as f64 * quantile)
        .round()
        .clamp(0.0, (values.len() - 1) as f64) as usize;
    values.get(index).copied()
}

#[allow(clippy::cast_precision_loss)]
fn ratio_i64(numerator: i64, denominator: i64) -> Option<f64> {
    (denominator > 0).then(|| numerator as f64 / denominator as f64)
}

#[allow(clippy::cast_precision_loss)]
fn hierarchy_score_buckets(connection: &Connection) -> Result<Vec<Value>> {
    let mut statement = connection.prepare(
        "SELECT c.hierarchy_score,t.pnl_micros
         FROM (
           SELECT candidate_id,MAX(hierarchy_score) AS hierarchy_score
           FROM compatibility_examples WHERE hierarchy_score IS NOT NULL GROUP BY candidate_id
         ) c
         JOIN trade_examples t ON t.candidate_id=c.candidate_id
         ORDER BY c.hierarchy_score",
    )?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, f64>(0)?, row.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let bounds = [0.0_f64, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.000_001];
    let mut output = Vec::new();
    for pair in bounds.windows(2) {
        let matching = rows
            .iter()
            .filter(|(score, _)| *score >= pair[0] && *score < pair[1])
            .collect::<Vec<_>>();
        let samples = i64::try_from(matching.len())?;
        let wins = i64::try_from(matching.iter().filter(|(_, pnl)| *pnl > 0).count())?;
        let total_pnl = matching.iter().map(|(_, pnl)| *pnl).sum::<i64>();
        output.push(json!({
            "minimumScore": pair[0],
            "maximumScore": pair[1].min(1.0),
            "samples": samples,
            "wins": wins,
            "winRate": ratio_i64(wins, samples),
            "expectancyMicros": (samples > 0).then(|| total_pnl as f64 / samples as f64),
            "totalPnlMicros": total_pnl,
            "authority": "SHADOW_ONLY_NO_EXECUTION_AUTHORITY",
            "population": "CONDITIONAL_ON_SIM_SELECTION",
        }));
    }
    Ok(output)
}

#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
fn daily_report(
    connection: &Connection,
    trading_date: &str,
    forecasts_seen: u64,
    outcomes_seen: u64,
    trades_seen: u64,
    compatibility_seen: u64,
) -> Result<Value> {
    let forecast_summary = query_json_rows(
        connection,
        "SELECT horizon_seconds,regime,COUNT(*),AVG(brier_score),AVG(log_loss),
                AVG(mean_quantile_loss),AVG(approximate_crps),AVG(p10_p90_covered),AVG(p25_p75_covered)
         FROM forecast_examples
         WHERE trading_date=?1 AND outcome_timestamp IS NOT NULL
         GROUP BY horizon_seconds,regime ORDER BY horizon_seconds,regime",
        trading_date,
        |row| {
            Ok(json!({
                "horizonSeconds": row.get::<_, i64>(0)?,
                "regime": row.get::<_, String>(1)?,
                "samples": row.get::<_, i64>(2)?,
                "meanBrier": row.get::<_, Option<f64>>(3)?,
                "meanLogLoss": row.get::<_, Option<f64>>(4)?,
                "meanQuantileLoss": row.get::<_, Option<f64>>(5)?,
                "meanCrps": row.get::<_, Option<f64>>(6)?,
                "p10P90Coverage": row.get::<_, Option<f64>>(7)?,
                "p25P75Coverage": row.get::<_, Option<f64>>(8)?,
            }))
        },
    )?;
    let trade_summary = query_json_rows(
        connection,
        "SELECT structure,COUNT(*),SUM(CASE WHEN pnl_micros > 0 THEN 1 ELSE 0 END),
                AVG(CASE WHEN pnl_micros > 0 THEN 1.0 ELSE 0.0 END),SUM(pnl_micros),AVG(pnl_micros)
         FROM trade_examples WHERE trading_date=?1 GROUP BY structure ORDER BY structure",
        trading_date,
        |row| {
            Ok(json!({
                "structure": row.get::<_, String>(0)?,
                "samples": row.get::<_, i64>(1)?,
                "wins": row.get::<_, i64>(2)?,
                "winRate": row.get::<_, Option<f64>>(3)?,
                "totalPnlMicros": row.get::<_, i64>(4)?,
                "expectancyMicros": row.get::<_, Option<f64>>(5)?,
            }))
        },
    )?;
    let barrier_summary = query_json_rows(
        connection,
        "SELECT b.horizon_seconds,b.side,b.normalized_distance,COUNT(*),
                AVG(b.probability_touch),AVG(b.touched),AVG(b.brier_score)
         FROM barrier_examples b
         JOIN forecast_examples f
           ON f.forecast_id=b.forecast_id AND f.horizon_seconds=b.horizon_seconds
         WHERE f.trading_date=?1
         GROUP BY b.horizon_seconds,b.side,b.normalized_distance
         ORDER BY b.horizon_seconds,b.side,b.normalized_distance",
        trading_date,
        |row| {
            Ok(json!({
                "horizonSeconds": row.get::<_, i64>(0)?,
                "side": row.get::<_, String>(1)?,
                "normalizedDistance": row.get::<_, f64>(2)?,
                "samples": row.get::<_, i64>(3)?,
                "modeledTouchProbability": row.get::<_, f64>(4)?,
                "realizedTouchRate": row.get::<_, f64>(5)?,
                "meanBrier": row.get::<_, f64>(6)?,
            }))
        },
    )?;
    let compatibility_summary = query_json_rows(
        connection,
        "SELECT structure_kind,objective,COUNT(*),
                SUM(CASE WHEN disposition IN ('SHADOW_REJECT','REJECT') THEN 1 ELSE 0 END),
                SUM(CASE WHEN disposition IN ('SHADOW_REJECT','REJECT')
                          AND realized_touched IS NOT NULL THEN 1 ELSE 0 END),
                SUM(COALESCE(remote_barrier_reached,0)),
                SUM(rejected_positive_modeled_ev)
         FROM compatibility_examples WHERE trading_date=?1
         GROUP BY structure_kind,objective ORDER BY structure_kind,objective",
        trading_date,
        |row| {
            let samples = row.get::<_, i64>(2)?;
            let rejected = row.get::<_, i64>(3)?;
            let matured_rejected = row.get::<_, i64>(4)?;
            let reached = row.get::<_, i64>(5)?;
            let positive_ev = row.get::<_, i64>(6)?;
            Ok(json!({
                "structureKind": row.get::<_, String>(0)?,
                "objective": row.get::<_, String>(1)?,
                "samples": samples,
                "rejected": rejected,
                "pruneRate": if samples > 0 { Some(rejected as f64 / samples as f64) } else { None },
                "maturedRejected": matured_rejected,
                "remoteBarrierReached": reached,
                "remoteBarrierReachedRate": if matured_rejected > 0 { Some(reached as f64 / matured_rejected as f64) } else { None },
                "rejectedPositiveModeledEv": positive_ev,
                "rejectedPositiveModeledEvRate": if rejected > 0 { Some(positive_ev as f64 / rejected as f64) } else { None },
                "estimatedScenarioEvaluationsSaved": rejected,
            }))
        },
    )?;
    Ok(json!({
        "schemaVersion": LEARNING_SCHEMA_VERSION,
        "status": "UNVALIDATED_LEARNING_EVIDENCE",
        "tradingDate": trading_date,
        "generatedAt": Utc::now(),
        "forecastsSeen": forecasts_seen,
        "outcomesSeen": outcomes_seen,
        "completedTradesSeen": trades_seen,
        "compatibilityExamplesSeen": compatibility_seen,
        "forecastSkill": forecast_summary,
        "barrierSkill": barrier_summary,
        "forecastCompatibility": compatibility_summary,
        "tradeSkill": trade_summary,
        "v4SkillMatrix": {
            "authority": SKILL_MATRIX_AUTHORITY,
            "promotionAuthority": "NONE"
        },
        "promotionAuthority": "NONE"
    }))
}

fn query_json_rows<F>(
    connection: &Connection,
    sql: &str,
    parameter: &str,
    mut mapper: F,
) -> Result<Vec<Value>>
where
    F: FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<Value>,
{
    let mut statement = connection.prepare(sql)?;
    let values = statement
        .query_map([parameter], |row| mapper(row))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(values)
}

fn count_rows(connection: &Connection, table: &str) -> Result<u64> {
    if !matches!(
        table,
        "forecast_examples"
            | "barrier_examples"
            | "trade_examples"
            | "compatibility_examples"
            | "counterfactual_trade_examples"
    ) {
        bail!("invalid count table")
    }
    let count: i64 = connection.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })?;
    u64::try_from(count).context("negative learning row count")
}

fn zstd_json(value: &Value) -> Result<Vec<u8>> {
    Ok(zstd::stream::encode_all(
        serde_json::to_vec(value)?.as_slice(),
        3,
    )?)
}

fn sample_rank(identity: &str) -> i64 {
    let digest = Sha256::digest(identity.as_bytes());
    let mut bytes = [0_u8; 8];
    bytes[1..].copy_from_slice(&digest[..7]);
    i64::from_be_bytes(bytes)
}

fn required_string<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .with_context(|| format!("missing string field {field}"))
}

fn required_i64(value: &Value, field: &str) -> Result<i64> {
    value
        .get(field)
        .and_then(Value::as_i64)
        .with_context(|| format!("missing integer field {field}"))
}

fn required_f64(value: &Value, field: &str) -> Result<f64> {
    value
        .get(field)
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
        .with_context(|| format!("missing finite numeric field {field}"))
}

fn optional_f64(value: &Value, field: &str) -> Result<Option<f64>> {
    let result = value.get(field).and_then(Value::as_f64);
    if result.is_some_and(|number| !number.is_finite()) {
        bail!("non-finite numeric field {field}")
    }
    Ok(result)
}

fn nested_optional_f64(value: Option<&Value>, field: &str) -> Result<Option<f64>> {
    value.map_or(Ok(None), |value| optional_f64(value, field))
}

fn bool_i64(value: &Value, field: &str) -> Result<i64> {
    Ok(i64::from(
        value
            .get(field)
            .and_then(Value::as_bool)
            .with_context(|| format!("missing boolean field {field}"))?,
    ))
}

fn validate_date(value: &str) -> Result<()> {
    chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .with_context(|| format!("invalid trading date {value}"))?;
    Ok(())
}

fn validate_input(path: &Path) -> Result<()> {
    let metadata = fs::metadata(path)
        .with_context(|| format!("required learning input {} is unavailable", path.display()))?;
    if !metadata.is_file() || metadata.len() > MAX_INPUT_BYTES {
        bail!("learning input {} is invalid or too large", path.display())
    }
    Ok(())
}

fn enforce_database_size(connection: &Connection, database: &Path, ceiling: u64) -> Result<u64> {
    let mut bytes = fs::metadata(database)?.len();
    if bytes > ceiling {
        connection.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
        bytes = fs::metadata(database)?.len();
    }
    if bytes > ceiling {
        bail!("bounded learning database is {bytes} bytes, above the {ceiling}-byte ceiling")
    }
    Ok(bytes)
}

fn prune_daily_reports(directory: &Path) -> Result<()> {
    let mut reports = fs::read_dir(directory)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter(|entry| {
            let path = entry.path();
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
                && path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| validate_date(stem).is_ok())
        })
        .collect::<Vec<_>>();
    reports.sort_by_key(std::fs::DirEntry::file_name);
    let remove_count = reports.len().saturating_sub(MAX_DAILY_REPORTS);
    for report in reports.into_iter().take(remove_count) {
        fs::remove_file(report.path())?;
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024].into_boxed_slice();
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().context("output path has no parent")?;
    fs::create_dir_all(parent)?;
    let partial = path.with_extension("partial");
    let mut file = File::create(&partial)?;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
    file.sync_all()?;
    fs::rename(partial, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use journal::{JournalRecord, JournalWriter};
    use tasty6_core::{ConfigHash, DerivedOrigin, EventEnvelope, EventId, Origin, SessionId};
    use tempfile::tempdir;

    #[test]
    fn legacy_and_current_structure_labels_share_one_taxonomy() {
        assert_eq!(
            normalize_structure_label("BULLCALLDEBIT"),
            "BULL_CALL_DEBIT"
        );
        assert_eq!(
            normalize_structure_label("bull_call_debit"),
            "BULL_CALL_DEBIT"
        );
        assert_eq!(
            normalize_structure_label("BEAR-PUT-DEBIT"),
            "BEAR_PUT_DEBIT"
        );
    }

    #[test]
    fn trade_training_cutoff_tracks_the_newest_cross_session_episode() {
        let older = NaiveDate::from_ymd_opt(2026, 9, 24).unwrap();
        let newer = NaiveDate::from_ymd_opt(2026, 9, 25).unwrap();
        let mut episode = TradeLearningEpisode {
            episode_id: "episode".to_owned(),
            trade_id: "trade".to_owned(),
            episode_class: "EXECUTED_TRADE".to_owned(),
            trading_date: newer,
            symbol: "AMD".to_owned(),
            structure: "LONG_CALL".to_owned(),
            opened_at: Utc::now(),
            closed_at: Utc::now(),
            result: "WIN".to_owned(),
            pnl_micros: 1,
            maximum_loss_micros: Some(1),
            return_on_defined_risk: Some(1.0),
            duration_seconds: Some(0),
            exit_trigger: None,
            fees_micros: None,
            wave_id: None,
            trigger_score: None,
            trigger_persistence_ms: None,
            wave_age_ms: None,
            remaining_move_bps: None,
            expected_pnl_micros: None,
            expected_return_on_risk: None,
            liquidity_score: None,
            fill_uncertainty_micros: None,
            decision_latency_ms: None,
            option_mfe_micros: None,
            option_mae_micros: None,
            maximum_available_option_pnl_micros: None,
            capture_ratio: None,
            exit_mark_age_ms: None,
            source_lag_ms: None,
            gate_name: None,
            gate_allowed: None,
            counterfactual_pnl_micros: None,
            evidence_authority: "SIM_OBSERVED".to_owned(),
        };
        assert_eq!(trade_training_cutoff(&[episode.clone()], older), newer);
        episode.trading_date = older;
        assert_eq!(trade_training_cutoff(&[episode], newer), older);
        assert_eq!(trade_training_cutoff(&[], newer), newer);
    }

    #[test]
    fn physical_database_ceiling_reclaims_deleted_pages_before_failing() {
        let directory = tempdir().unwrap();
        let database = directory.path().join("bounded.sqlite");
        let connection = Connection::open(&database).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE payload(value BLOB NOT NULL);
                 INSERT INTO payload(value) VALUES(zeroblob(1048576));
                 DELETE FROM payload;",
            )
            .unwrap();
        let before = fs::metadata(&database).unwrap().len();
        assert!(before > 100_000);
        let after = enforce_database_size(&connection, &database, 100_000).unwrap();
        assert!(after < before);
        assert!(after <= 100_000);
    }

    #[test]
    fn frozen_campaign_manifest_matches_the_compiler_contract() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("campaign.json");
        fs::write(
            &path,
            include_bytes!("../../../../config/strike-campaign-v3.1.json"),
        )
        .unwrap();
        let identity = load_strike_campaign_manifest(&path).unwrap();
        assert_eq!(identity.manifest.campaign_id, "TASTYCAST_V3_1_CAMPAIGN_001");
        assert_eq!(identity.sha256.len(), 64);
    }

    #[test]
    fn unqualified_session_can_omit_the_frozen_campaign_manifest() {
        let arguments = Arguments::try_parse_from([
            "tasty6-learning-compiler",
            "session-root",
            "--trading-date",
            "2026-09-29",
        ])
        .unwrap();
        assert!(arguments.strike_campaign_manifest.is_none());
    }

    #[test]
    fn learning_schema_migrations_are_idempotent_when_new_tables_already_exist() {
        let connection = Connection::open_in_memory().unwrap();
        initialize_schema(&connection).unwrap();
        connection
            .execute(
                "UPDATE metadata SET value='1' WHERE key='schema_version'",
                [],
            )
            .unwrap();
        initialize_schema(&connection).unwrap();
        let schema: String = connection
            .query_row(
                "SELECT value FROM metadata WHERE key='schema_version'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(schema, LEARNING_SCHEMA_VERSION.to_string());
    }

    #[test]
    fn learning_schema_and_pruning_are_bounded() {
        let directory = tempdir().unwrap();
        let connection = Connection::open(directory.path().join("learning.sqlite")).unwrap();
        initialize_schema(&connection).unwrap();
        for index in 0..5_010 {
            connection
                .execute(
                    "INSERT INTO forecast_examples(
                       forecast_id,horizon_seconds,session_id,trading_date,symbol,
                       decision_timestamp,ensemble_version,config_hash,regime,quality,
                       probability_up,expected_return,direction_agreement,forecast_dispersion,
                       sample_rank,forecast_payload_zstd
                     ) VALUES(?,300,'s','2026-09-18','AMD','2026-09-18T14:30:00Z',
                              'e','c','TREND_UP','HIGH',0.7,0.01,0.8,0.1,?,X'00')",
                    params![format!("forecast-{index}"), index],
                )
                .unwrap();
        }
        prune_learning_store(&connection).unwrap();
        assert_eq!(count_rows(&connection, "forecast_examples").unwrap(), 5_000);
    }

    #[test]
    fn deterministic_sample_rank_is_stable_and_nonnegative() {
        assert_eq!(sample_rank("forecast/1"), sample_rank("forecast/1"));
        assert_ne!(sample_rank("forecast/1"), sample_rank("forecast/2"));
        assert!(sample_rank("forecast/1") >= 0);
    }

    #[test]
    fn direction_state_uses_raw_probability_and_one_symbol_day_bin_observation() {
        let directory = tempdir().unwrap();
        let connection = Connection::open_in_memory().unwrap();
        initialize_schema(&connection).unwrap();
        for (id, raw_probability, served_probability, rank) in
            [("first", 0.90, 0.10, 1_i64), ("second", 0.92, 0.20, 2_i64)]
        {
            let payload = zstd_json(&json!({
                "horizon": {"rawProbabilityUp": raw_probability}
            }))
            .unwrap();
            connection
                .execute(
                    "INSERT INTO forecast_examples(
                       forecast_id,horizon_seconds,session_id,trading_date,symbol,
                       decision_timestamp,ensemble_version,config_hash,regime,quality,
                       probability_up,expected_return,direction_agreement,forecast_dispersion,
                       sample_rank,forecast_payload_zstd,outcome_timestamp,realized_return
                     ) VALUES(?,300,'session','2026-09-24','SPY','2026-09-24T14:30:00Z',
                              'ensemble','config','TREND_UP','HIGH',?,0.01,0.8,0.1,?,?,
                              '2026-09-24T14:35:00Z',0.01)",
                    params![id, served_probability, rank, payload],
                )
                .unwrap();
        }
        fs::create_dir_all(directory.path().join("calibration")).unwrap();
        rebuild_direction_state(&connection, directory.path()).unwrap();
        let state: Value = serde_json::from_slice(
            &fs::read(
                directory
                    .path()
                    .join("calibration/adaptive-direction-state.json"),
            )
            .unwrap(),
        )
        .unwrap();
        let observations = state["buckets"]["300"].as_array().unwrap();
        assert_eq!(observations.len(), 1);
        assert_eq!(observations[0]["probabilityUp"], 0.90);
        assert_eq!(state["version"], DIRECTION_CALIBRATION_VERSION);
    }

    #[test]
    fn day_block_evidence_reports_challenger_skill_without_row_independence() {
        let rows = ["2026-09-16", "2026-09-17"]
            .into_iter()
            .flat_map(|date| {
                [true, false]
                    .into_iter()
                    .map(move |touched| StrikeEvidenceRow {
                        trading_date: date.to_owned(),
                        symbol: "AMD".to_owned(),
                        regime: "TREND_UP".to_owned(),
                        time_bucket: "UTC_12_17".to_owned(),
                        horizon_seconds: 300,
                        side: "UPSIDE".to_owned(),
                        distance_label: "1.0σ".to_owned(),
                        analytical_probability: if touched { 0.60 } else { 0.40 },
                        challenger_probability: if touched { 0.80 } else { 0.20 },
                        touched,
                        first_touch_seconds: touched.then_some(100.0),
                        analytical_touch_time_p50_seconds: touched.then_some(140.0),
                        challenger_touch_time_p50_seconds: touched.then_some(110.0),
                    })
            })
            .collect::<Vec<_>>();
        let comparison = comparison_for("ALL", &rows);
        assert_eq!(comparison.evidence_days, 2);
        assert_eq!(comparison.evidence_status, "INSUFFICIENT");
        assert!(comparison.challenger_brier < comparison.analytical_brier);
        assert!(
            comparison
                .brier_skill_score
                .is_some_and(|value| value > 0.0)
        );
        assert!(
            comparison
                .brier_delta_ci95_upper
                .is_some_and(|value| value < 0.0)
        );
        assert!(
            comparison.challenger_touch_time_mae_seconds
                < comparison.analytical_touch_time_mae_seconds
        );
    }

    #[test]
    fn market_session_phase_is_dst_aware_and_market_relative() {
        assert_eq!(market_session_phase("2026-09-18T13:35:00Z"), "OPEN_0_15");
        assert_eq!(market_session_phase("2026-01-16T14:35:00Z"), "OPEN_0_15");
        assert_eq!(market_session_phase("2026-09-18T16:30:00Z"), "MIDDAY");
        assert_eq!(
            market_session_phase("not-a-timestamp"),
            "UNKNOWN_SESSION_PHASE"
        );
    }

    #[test]
    fn grid_macro_and_time_integrated_brier_keep_distinct_weighting() {
        let rows = [(60_u32, 0.0_f64, 1.0_f64), (300_u32, 1.0_f64, 0.0_f64)]
            .into_iter()
            .map(
                |(horizon_seconds, analytical_probability, challenger_probability)| {
                    StrikeEvidenceRow {
                        trading_date: "2026-09-18".to_owned(),
                        symbol: "AMD".to_owned(),
                        regime: "TREND_UP".to_owned(),
                        time_bucket: "OPEN_0_15".to_owned(),
                        horizon_seconds,
                        side: "UPSIDE".to_owned(),
                        distance_label: "1.0σ".to_owned(),
                        analytical_probability,
                        challenger_probability,
                        touched: false,
                        first_touch_seconds: None,
                        analytical_touch_time_p50_seconds: None,
                        challenger_touch_time_p50_seconds: None,
                    }
                },
            )
            .collect::<Vec<_>>();
        let grid = grid_macro_brier_scores(&rows);
        let integrated = time_integrated_brier_scores(&rows);
        assert_eq!(grid, (Some(0.5), Some(0.5)));
        assert_eq!(integrated, (Some(0.8), Some(0.2)));
    }

    #[test]
    fn barrier_hazard_artifact_uses_censored_first_touch_episodes() {
        let directory = tempdir().unwrap();
        let database = directory.path().join("learning.sqlite");
        let connection = Connection::open(&database).unwrap();
        initialize_schema(&connection).unwrap();
        for (index, date, decision_time, first_touch) in [
            (1, "2026-09-16", "14:30:00", Some(75.0_f64)),
            (2, "2026-09-17", "14:30:00", None),
            (3, "2026-09-17", "14:30:15", Some(90.0_f64)),
        ] {
            let forecast_id = format!("forecast-{index}");
            connection
                .execute(
                    "INSERT INTO forecast_examples(
                       forecast_id,horizon_seconds,session_id,trading_date,symbol,
                       decision_timestamp,ensemble_version,config_hash,regime,quality,
                       probability_up,expected_return,direction_agreement,forecast_dispersion,
                       sample_rank,forecast_payload_zstd
                     ) VALUES(?1,1800,'s',?2,'AMD',?3,'e','c','TREND_UP','HIGH',
                              0.7,0.01,0.8,0.1,?4,X'00')",
                    params![forecast_id, date, format!("{date}T{decision_time}Z"), index],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO barrier_examples(
                       forecast_id,horizon_seconds,side,normalized_distance,barrier_price,
                       probability_touch,probability_terminal_cross,touched,first_touch_seconds,
                       modeled_touch_time_p50_seconds,brier_score,trading_date,
                       feature_cutoff_timestamp,censor_seconds,event_observed,sample_rank
                     ) VALUES(?1,1800,'UPSIDE',1.0,101.0,0.4,0.2,?2,?3,120.0,0.16,
                              ?4,?5,1800,?2,?6)",
                    params![
                        forecast_id,
                        i64::from(first_touch.is_some()),
                        first_touch,
                        date,
                        format!("{date}T{decision_time}Z"),
                        index,
                    ],
                )
                .unwrap();
        }
        connection
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
        rebuild_barrier_hazard_model(&connection, directory.path(), &database).unwrap();
        let artifact: BarrierHazardModelArtifact = serde_json::from_slice(
            &fs::read(directory.path().join("barrier-hazard-shadow.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(artifact.authority, BARRIER_HAZARD_AUTHORITY);
        assert_eq!(artifact.episode_count, 2);
        assert_eq!(artifact.raw_episode_count, 3);
        assert_eq!(artifact.effective_training_episode_count, 2);
        assert_eq!(
            artifact.thinning_policy_version,
            HAZARD_THINNING_POLICY_VERSION
        );
        assert_eq!(artifact.training_cutoff_date, "2026-09-17");
        assert_eq!(artifact.bins.len(), 1);
        assert_eq!(artifact.bins[0].intervals[0].end_seconds, 30);
        assert_eq!(artifact.bins[0].intervals[2].events, 1);
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn admission_exploration_outcomes_enter_the_bounded_learning_store() {
        let directory = tempdir().unwrap();
        let session_root = directory.path().join("session");
        let journal_path = session_root.join("engine/runs/run-1/compatibility-counterfactuals.t6j");
        fs::create_dir_all(journal_path.parent().unwrap()).unwrap();
        let at = Utc::now();
        let event_id = EventId::derived("counterfactual-import-test");
        let event = EventEnvelope {
            event_id,
            event_type: "COUNTERFACTUAL_RESEARCH_TRADE_OUTCOME".to_owned(),
            schema_version: 1,
            session_id: SessionId::derived("counterfactual-import-test"),
            causation_id: None,
            correlation_id: event_id,
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "test".to_owned(),
                producer_sequence: 1,
            }),
            decision_timestamp: at,
            config_hash: ConfigHash("a".repeat(64)),
            code_version: "test".to_owned(),
            payload: json!({
                "counterfactualId":"counterfactual-1",
                "compatibilityId":"compatibility-1",
                "candidateId":"candidate-1",
                "predictionId":"prediction-1",
                "symbol":"AMD",
                "structure":"BULLCALLDEBIT",
                "openedAt":"2026-09-18T14:30:00Z",
                "closedAt":"2026-09-18T14:35:00Z",
                "realizedPnlMicros":12_000_000,
                "returnOnRisk":0.12,
                "result":"WIN",
                "exitTrigger":"PROFIT_TARGET",
                "maximumLossMicros":100_000_000,
                "lane":"ADMISSION_EXPLORATION",
                "entryEvidence": {
                    "modeledExpectedPnlMicros":8_000_000.0,
                    "stressedExpectedPnlMicros":3_000_000.0,
                    "expectedReturnOnRisk":0.08,
                    "liquidityScore":72.0,
                    "fillUncertaintyMicros":4_000_000,
                    "horizonSeconds":300,
                    "regime":"TREND_UP"
                },
                "sampling": {
                    "campaignId":"TASTYCAST_V3_1_CAMPAIGN_001",
                    "eligibleRejectedCount":42,
                    "eligibleStratumCount":21,
                    "sampledCount":2,
                    "inclusionProbability":1.0/21.0,
                    "samplingPolicyVersion":"TASTY6_COUNTERFACTUAL_STRATIFIED_HASH_V2",
                    "samplingHash":"a".repeat(64),
                    "structureFamily":"BULL_CALL_DEBIT",
                    "barrierDistanceBucket":"1.0SIGMA",
                    "objective":"REACH_ECONOMIC_BREAKEVEN"
                },
                "authority":"RESEARCH_ONLY_NO_EXECUTION_AUTHORITY"
            }),
        };
        let mut writer = JournalWriter::open(&journal_path).unwrap();
        writer
            .append(&JournalRecord::from_event(&event).unwrap())
            .unwrap();
        drop(writer);
        let connection = Connection::open(directory.path().join("learning.sqlite")).unwrap();
        initialize_schema(&connection).unwrap();

        assert_eq!(
            import_counterfactual_journals(&connection, &session_root).unwrap(),
            1
        );
        assert_eq!(
            count_rows(&connection, "counterfactual_trade_examples").unwrap(),
            1
        );
        let imported: (String, i64, f64, String) = connection
            .query_row(
                "SELECT campaign_id,eligible_rejected_count,inclusion_probability,lane
                 FROM counterfactual_trade_examples",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(imported.0, "TASTYCAST_V3_1_CAMPAIGN_001");
        assert_eq!(imported.1, 42);
        assert!((imported.2 - 1.0 / 21.0).abs() < f64::EPSILON);
        assert_eq!(imported.3, "ADMISSION_EXPLORATION");

        publish_after_cost_edge_artifact(&connection, directory.path()).unwrap();
        let artifact: Value = serde_json::from_slice(
            &fs::read(directory.path().join("after-cost-edge-shadow.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(artifact["authority"], AFTER_COST_EDGE_AUTHORITY);
        assert_eq!(artifact["sourceLane"], "ADMISSION_EXPLORATION");
        assert_eq!(artifact["segments"][0]["status"], "INSUFFICIENT_EVIDENCE");

        let gate_episodes = load_gate_learning_episodes(&connection).unwrap();
        assert_eq!(gate_episodes.len(), 1);
        assert_eq!(gate_episodes[0].episode_class, "REJECTED_COUNTERFACTUAL");
        let learners = compile_trade_learners(
            &gate_episodes,
            NaiveDate::from_ymd_opt(2026, 9, 18).unwrap(),
            30,
            5,
        )
        .unwrap();
        let gate = learners
            .learners
            .iter()
            .find(|report| report.learner == tasty6_wave::TradeLearnerKind::GateValue)
            .unwrap();
        assert_eq!(gate.eligible_episodes, 1);
        assert_eq!(gate.missing_evidence_episodes, 0);
        assert!(
            gate.segments[0]
                .segment
                .starts_with("ADMISSION_POLICY__BLOCKED")
        );
    }

    #[test]
    fn v4_skill_matrix_scores_analytical_and_empirical_barriers() {
        let directory = tempdir().unwrap();
        let connection = Connection::open(directory.path().join("learning.sqlite")).unwrap();
        initialize_schema(&connection).unwrap();
        let schema: String = connection
            .query_row(
                "SELECT value FROM metadata WHERE key='schema_version'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(schema, LEARNING_SCHEMA_VERSION.to_string());
        for index in 1..=12 {
            let date = format!("2026-09-{index:02}");
            let forecast_id = format!("forecast-{index}");
            connection
                .execute(
                    "INSERT INTO forecast_examples(
                       forecast_id,horizon_seconds,session_id,trading_date,symbol,
                       decision_timestamp,ensemble_version,config_hash,regime,quality,
                       probability_up,expected_return,direction_agreement,forecast_dispersion,
                       sample_rank,forecast_payload_zstd
                     ) VALUES(?1,300,'s',?2,'AMD',?3,'e','c','TREND_UP','HIGH',
                              0.7,0.01,0.8,0.1,?4,X'00')",
                    params![forecast_id, date, format!("{date}T13:35:00Z"), index],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO barrier_examples(
                       forecast_id,horizon_seconds,side,normalized_distance,barrier_price,
                       probability_touch,probability_terminal_cross,touched,first_touch_seconds,
                       modeled_touch_time_p50_seconds,challenger_probability_touch,
                       challenger_touch_time_p50_seconds,brier_score,trading_date,
                       feature_cutoff_timestamp,censor_seconds,event_observed,sample_rank
                     ) VALUES(?1,300,'UPSIDE',1.0,101.0,0.8,0.5,0,NULL,120.0,0.1,90.0,0.64,
                              ?2,?3,300,0,?4)",
                    params![forecast_id, date, format!("{date}T13:35:00Z"), index],
                )
                .unwrap();
        }
        rebuild_skill_maps(&connection).unwrap();
        rebuild_skill_matrix_v4(&connection).unwrap();
        publish_v4_skill_artifacts(&connection, directory.path()).unwrap();
        let a0_brier: f64 = connection
            .query_row(
                "SELECT mean_brier FROM skill_matrix_v4
                 WHERE model_id='A0' AND hierarchy_level='MODEL'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let a1_brier: f64 = connection
            .query_row(
                "SELECT mean_brier FROM skill_matrix_v4
                 WHERE model_id='A1' AND hierarchy_level='MODEL'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(a1_brier < a0_brier);
        let artifact: tasty6_tastycast::v4_skill::SkillMatrixArtifact = serde_json::from_slice(
            &fs::read(directory.path().join("skill-matrix-v4.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(artifact.authority, SKILL_MATRIX_AUTHORITY);
        assert_eq!(artifact.status, "RESEARCH_ONLY");
        assert_eq!(artifact.training_cutoff_date, "2026-09-12");
        let correlation: f64 = connection
            .query_row(
                "SELECT residual_correlation FROM residual_correlation_v4
                 WHERE model_id_left='A0' AND model_id_right='A1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(correlation.is_finite());
        let barrier_skill: i64 = connection
            .query_row("SELECT COUNT(*) FROM barrier_skill", [], |row| row.get(0))
            .unwrap();
        assert_eq!(barrier_skill, 1);
    }

    #[test]
    fn example_v4_campaign_does_not_write_live_state() {
        let directory = tempdir().unwrap();
        let connection = Connection::open(directory.path().join("learning.sqlite")).unwrap();
        initialize_schema(&connection).unwrap();
        let example = directory.path().join("example.json");
        fs::write(
            &example,
            include_bytes!("../../../../config/campaign-manifest-v4.example.json"),
        )
        .unwrap();
        publish_v4_campaign_state(&connection, directory.path(), Some(&example)).unwrap();
        assert!(!directory.path().join("campaign-state-v4.json").exists());
        assert!(
            !directory
                .path()
                .join("forecast-compatibility-activation.json")
                .exists()
        );
    }

    #[test]
    fn frozen_v4_campaign_state_is_research_only() {
        let directory = tempdir().unwrap();
        let connection = Connection::open(directory.path().join("learning.sqlite")).unwrap();
        initialize_schema(&connection).unwrap();
        for index in 1..=12 {
            let date = format!("2026-09-{index:02}");
            let forecast_id = format!("forecast-{index}");
            connection
                .execute(
                    "INSERT INTO forecast_examples(
                       forecast_id,horizon_seconds,session_id,trading_date,symbol,
                       decision_timestamp,ensemble_version,config_hash,regime,quality,
                       probability_up,expected_return,direction_agreement,forecast_dispersion,
                       sample_rank,forecast_payload_zstd
                     ) VALUES(?1,300,'s',?2,'AMD',?3,'e','c','TREND_UP','HIGH',
                              0.7,0.01,0.8,0.1,?4,X'00')",
                    params![forecast_id, date, format!("{date}T13:35:00Z"), index],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO barrier_examples(
                       forecast_id,horizon_seconds,side,normalized_distance,barrier_price,
                       probability_touch,probability_terminal_cross,touched,first_touch_seconds,
                       modeled_touch_time_p50_seconds,challenger_probability_touch,
                       challenger_touch_time_p50_seconds,brier_score,trading_date,
                       feature_cutoff_timestamp,censor_seconds,event_observed,sample_rank
                     ) VALUES(?1,300,'UPSIDE',1.0,101.0,0.8,0.5,0,NULL,120.0,0.1,90.0,0.64,
                              ?2,?3,300,0,?4)",
                    params![forecast_id, date, format!("{date}T13:35:00Z"), index],
                )
                .unwrap();
        }
        let manifest = directory.path().join("campaign.json");
        let mut value = serde_json::from_slice::<serde_json::Value>(include_bytes!(
            "../../../../config/campaign-manifest-v4.example.json"
        ))
        .unwrap();
        value["status"] = serde_json::Value::String("FROZEN".to_owned());
        value["minimumUniqueDays"] = serde_json::Value::from(10);
        value["minimumSamples"] = serde_json::Value::from(10);
        fs::write(&manifest, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        publish_v4_campaign_state(&connection, directory.path(), Some(&manifest)).unwrap();
        let state: tasty6_tastycast::v4_campaign::V4CampaignState = serde_json::from_slice(
            &fs::read(directory.path().join("campaign-state-v4.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(state.authority, V4_CAMPAIGN_STATE_AUTHORITY);
        assert_eq!(state.live_trading_authority, "NONE");
        assert!(
            state.assigned_lifecycle
                <= tasty6_tastycast::v4_campaign::CampaignLifecycle::Reviewable
        );
        assert!(
            !directory
                .path()
                .join("forecast-compatibility-activation.json")
                .exists()
        );
    }

    fn insert_scored_session(connection: &Connection, include_downside: bool) {
        for index in 1..=12 {
            let date = format!("2026-09-{index:02}");
            let forecast_id = format!("forecast-{index}");
            let payload = zstd_json(&json!({
                "competingRisks": [{
                    "horizonSeconds": 300,
                    "targetSide": "UPSIDE",
                    "normalizedDistance": 1.0,
                    "probabilityTargetFirst": 0.8
                }],
                "jointPriceIv": [{
                    "horizonSeconds": 300,
                    "expectedIvChangePoints": 0.25
                }]
            }))
            .unwrap();
            connection
                .execute(
                    "INSERT INTO forecast_examples(
                       forecast_id,horizon_seconds,session_id,trading_date,symbol,
                       decision_timestamp,ensemble_version,config_hash,regime,quality,
                       probability_up,expected_return,direction_agreement,forecast_dispersion,
                       sample_rank,forecast_payload_zstd,realized_iv_change_points,realized_return
                     ) VALUES(?1,300,'s',?2,'AMD',?3,'e','c','TREND_UP','HIGH',
                              0.7,0.01,0.8,0.1,?4,?5,0.4,0.01)",
                    params![
                        forecast_id,
                        date,
                        format!("{date}T13:35:00Z"),
                        index,
                        payload
                    ],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO barrier_examples(
                       forecast_id,horizon_seconds,side,normalized_distance,barrier_price,
                       probability_touch,probability_terminal_cross,touched,first_touch_seconds,
                       modeled_touch_time_p50_seconds,brier_score,trading_date,
                       feature_cutoff_timestamp,censor_seconds,event_observed,sample_rank
                     ) VALUES(?1,300,'UPSIDE',1.0,101.0,0.8,0.5,1,40.0,120.0,0.04,
                              ?2,?3,300,1,?4)",
                    params![forecast_id, date, format!("{date}T13:35:00Z"), index],
                )
                .unwrap();
            if include_downside {
                connection
                    .execute(
                        "INSERT INTO barrier_examples(
                           forecast_id,horizon_seconds,side,normalized_distance,barrier_price,
                           probability_touch,probability_terminal_cross,touched,first_touch_seconds,
                           modeled_touch_time_p50_seconds,brier_score,trading_date,
                           feature_cutoff_timestamp,censor_seconds,event_observed,sample_rank
                         ) VALUES(?1,300,'DOWNSIDE',1.0,99.0,0.2,0.1,0,NULL,120.0,0.04,
                                  ?2,?3,300,0,?4)",
                        params![forecast_id, date, format!("{date}T13:35:00Z"), index],
                    )
                    .unwrap();
            }
        }
    }

    #[test]
    fn a4_and_a5_are_scored_from_compact_payloads_when_the_v4_journal_is_absent() {
        let directory = tempdir().unwrap();
        let connection = Connection::open(directory.path().join("learning.sqlite")).unwrap();
        initialize_schema(&connection).unwrap();
        insert_scored_session(&connection, true);
        rebuild_skill_matrix_v4(&connection).unwrap();
        let a4: f64 = connection
            .query_row(
                "SELECT mean_brier FROM skill_matrix_v4 WHERE model_id='A4' AND hierarchy_level='MODEL'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let a5: f64 = connection
            .query_row(
                "SELECT mean_brier FROM skill_matrix_v4 WHERE model_id='A5' AND hierarchy_level='MODEL'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!((a4 - 0.04).abs() < 1e-9);
        assert!(a5.abs() < 1e-9);
    }

    #[test]
    fn model_forecast_journal_is_imported_and_extra_models_join_barrier_labels() {
        let directory = tempdir().unwrap();
        let connection = Connection::open(directory.path().join("learning.sqlite")).unwrap();
        initialize_schema(&connection).unwrap();
        insert_scored_session(&connection, true);
        let journal = directory.path().join("model-forecasts.t6j");
        let mut writer = JournalWriter::open_append_only(&journal).unwrap();
        let event_id = EventId::derived("model-forecast-import");
        let event = EventEnvelope {
            event_id,
            event_type: "TASTYCAST_MODEL_FORECAST".to_owned(),
            schema_version: 1,
            session_id: SessionId::derived("model-forecast-import"),
            causation_id: None,
            correlation_id: event_id,
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "test".to_owned(),
                producer_sequence: 1,
            }),
            decision_timestamp: DateTime::parse_from_rfc3339("2026-09-01T13:35:00Z")
                .unwrap()
                .to_utc(),
            config_hash: ConfigHash("a".repeat(64)),
            code_version: "test".to_owned(),
            payload: json!({
                "contractVersion": "TASTYCAST_V4_MODEL_FORECAST_V1",
                "parentForecastId": "forecast-1",
                "symbol": "AMD",
                "decisionTimestamp": "2026-09-01T13:35:00Z",
                "served": {"servedId": "s"},
                "forecasts": [{
                    "identity": {"modelId": "ANALOG"},
                    "context": {"horizonSeconds": 300},
                    "uncertainty": {"modelStatus": "AVAILABLE"},
                    "raw": {
                        "barrierSurface": {
                            "points": [{
                                "side": "UPSIDE",
                                "normalizedDistance": 1.0,
                                "probabilityTouch": 0.25,
                                "touchTimeP50Seconds": 80.0
                            }]
                        }
                    }
                }, {
                    "identity": {"modelId": "A4"},
                    "context": {"horizonSeconds": 300},
                    "uncertainty": {"modelStatus": "AVAILABLE"},
                    "raw": {"competingRisk": {"targetFirst": 0.9, "stopFirst": 0.05, "neither": 0.05}}
                }]
            }),
        };
        writer
            .append(&JournalRecord::from_event(&event).unwrap())
            .unwrap();
        drop(writer);
        assert_eq!(
            import_model_forecasts(&connection, &journal, "2026-09-01").unwrap(),
            2
        );
        rebuild_skill_matrix_v4(&connection).unwrap();
        let analog: f64 = connection
            .query_row(
                "SELECT mean_brier FROM skill_matrix_v4
                 WHERE model_id='ANALOG' AND hierarchy_level='MODEL'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let a4: f64 = connection
            .query_row(
                "SELECT mean_brier FROM skill_matrix_v4 WHERE model_id='A4' AND hierarchy_level='MODEL'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!((analog - (0.25_f64 - 1.0).powi(2)).abs() < 1e-9);
        assert!(a4 < 0.04);
    }
}
