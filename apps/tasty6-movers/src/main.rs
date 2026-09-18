use anyhow::{Context, Result, bail};
use chrono::Utc;
use clap::{Args, Parser, Subcommand};
use journal::{JournalReader, JournalRecord, JournalWriter, SegmentManifest};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_core::{
    CURRENT_SCHEMA_VERSION, DerivedOrigin, EventEnvelope, EventId, Origin, canonical_json,
};
use tasty6_movers::{
    DailyMoverTracker, DailyTrackingConfig, MoverConfig, MoverEngine, MoverObservation,
    MoverWindow, TrackingUpdate,
};
use tasty6_replay::{SnapshotBuilder, restore_snapshot_fast};

#[derive(Parser, Debug)]
#[command(name = "tasty6-movers")]
#[command(about = "Deterministic Tasty 6 point-in-time mover engine")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    Compute(ComputeArguments),
    Compare(CompareArguments),
}

#[derive(Args, Debug)]
struct ComputeArguments {
    replay_dir: PathBuf,
    #[arg(long)]
    output_dir: PathBuf,
    #[arg(long, value_delimiter = ',', default_value = "SPY")]
    symbols: Vec<String>,
    #[arg(long, default_value = "60,300,900,23400")]
    windows: String,
    /// Persist only the top N gainers and top N decliners per window. The full configured
    /// universe is still ranked and included in the deterministic ranking hash.
    #[arg(long, default_value_t = 10)]
    persist_direction_limit: u32,
    /// Minimum time between complete mover ranking frames. Market state is still consumed between
    /// frames, but ranking and durable output are deliberately bounded.
    #[arg(long, default_value_t = 30)]
    decision_interval_seconds: u32,
}

#[derive(Args, Debug)]
struct CompareArguments {
    left_report: PathBuf,
    right_report: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct MoverReport {
    schema_version: u16,
    source_events_sha256: String,
    source_snapshots_sha256: String,
    config_hash: String,
    code_version: String,
    evaluated_observation_count: u64,
    observation_count: u64,
    persisted_direction_limit: u32,
    decision_interval_seconds: u32,
    sample_bucket_seconds: u32,
    rolling_history_seconds: u32,
    peak_retained_samples: u64,
    tracking_frame_count: u64,
    tracked_symbols: Vec<String>,
    observations_sha256: String,
    rankings_sha256: String,
}

#[derive(Serialize)]
struct RankingProjection<'a> {
    symbol: &'a str,
    decision_timestamp: chrono::DateTime<Utc>,
    trading_session_date: &'a str,
    window: &'a MoverWindow,
    price: Option<f64>,
    absolute_return: Option<f64>,
    relative_return: Option<f64>,
    volume_ratio: Option<f64>,
    realized_volatility_change: Option<f64>,
    implied_volatility_change: Option<f64>,
    direction: tasty6_movers::MoverDirection,
    rank: Option<u32>,
    previous_rank: Option<u32>,
    rank_velocity: Option<i32>,
    direction_rank: Option<u32>,
    previous_direction_rank: Option<u32>,
    direction_rank_velocity: Option<i32>,
    rank_persistence: u32,
    spread_quality: Option<f64>,
    data_freshness_ms: Option<u64>,
    score: Option<f64>,
    status: tasty6_movers::MoverStatus,
    reason_codes: &'a [String],
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Compute(arguments) => compute(&arguments),
        Command::Compare(arguments) => compare(&arguments),
    }
}

#[allow(clippy::too_many_lines)]
fn compute(arguments: &ComputeArguments) -> Result<()> {
    if arguments.output_dir.exists() {
        bail!("refusing to overwrite mover output directory")
    }
    if arguments.persist_direction_limit == 0 || arguments.persist_direction_limit > 50 {
        bail!("persist-direction-limit must be between 1 and 50")
    }
    if arguments.decision_interval_seconds == 0 || arguments.decision_interval_seconds > 300 {
        bail!("decision-interval-seconds must be between 1 and 300")
    }
    let windows = parse_windows(&arguments.windows)?;
    let mut config = MoverConfig::vertical_slice(
        arguments
            .symbols
            .first()
            .context("at least one symbol is required")?,
    );
    config.symbols = arguments
        .symbols
        .iter()
        .map(|symbol| symbol.to_ascii_uppercase())
        .collect();
    config.benchmark_symbol = config
        .symbols
        .iter()
        .find(|symbol| symbol.as_str() == "SPY")
        .cloned();
    config.windows = windows;
    config.decision_interval_ms = u64::from(arguments.decision_interval_seconds) * 1_000;
    let focused_symbols = config.symbols.clone();
    let code_version = executable_code_version()?;
    let mut engine = MoverEngine::new(config, &code_version)?;
    fs::create_dir_all(&arguments.output_dir)?;
    let events_path = arguments.replay_dir.join("canonical.t6j");
    let snapshots_path = arguments.replay_dir.join("snapshots.t6j");
    // These replay journals have already passed the segment-wide duplicate audit. Keep checksum
    // and envelope validation here without retaining millions of historical IDs in hot memory.
    let mut events = JournalReader::open_streaming(&events_path)?;
    let mut snapshots = JournalReader::open_streaming(&snapshots_path)?;
    let output_path = arguments.output_dir.join("movers.t6j");
    let mut output = JournalWriter::open_append_only(&output_path)?;
    let tracking_path = arguments.output_dir.join("tracking.t6j");
    let mut tracking_output = JournalWriter::open_append_only(&tracking_path)?;
    let mut digest = Sha256::new();
    let mut ranking_digest = Sha256::new();
    let mut count = 0_u64;
    let mut evaluated_count = 0_u64;
    let mut tracking_frame_count = 0_u64;
    let mut peak_retained_samples = 0_u64;
    let mut tracked_symbols = BTreeSet::new();
    let mut tracker = DailyMoverTracker::new(DailyTrackingConfig::default());
    let mut latest_tracking: Option<TrackingUpdate> = None;
    let mut snapshot_builder = SnapshotBuilder::for_symbols(focused_symbols);
    loop {
        let event = events
            .read_next()?
            .map(|value| value.to_event())
            .transpose()?;
        let snapshot = snapshots
            .read_next()?
            .map(|value| value.to_event())
            .transpose()?;
        match (event, snapshot) {
            (None, None) => break,
            (Some(event), Some(snapshot_event)) => {
                let snapshot =
                    restore_snapshot_fast(&mut snapshot_builder, &event, snapshot_event.payload)?;
                let observations = engine.apply(&event, &snapshot)?;
                peak_retained_samples = peak_retained_samples
                    .max(u64::try_from(engine.retained_sample_count()).unwrap_or(u64::MAX));
                if let Some(observation) = observations.first() {
                    let tracking = tracker.update(
                        &observation.trading_session_date,
                        observation.decision_timestamp,
                        &observations,
                        &BTreeSet::new(),
                    );
                    tracking_frame_count = tracking_frame_count.saturating_add(1);
                    tracking_output.append(&JournalRecord::from_event(&tracking_event(
                        &event,
                        &tracking,
                        tracking_frame_count,
                    )?)?)?;
                    tracked_symbols
                        .extend(tracking.roster.iter().map(|tracked| tracked.symbol.clone()));
                    latest_tracking = Some(tracking);
                }
                for observation in observations {
                    ranking_digest.update(canonical_json(&ranking_projection(&observation))?);
                    evaluated_count = evaluated_count.saturating_add(1);
                    if !in_persisted_direction_slice(
                        &observation,
                        arguments.persist_direction_limit,
                    ) {
                        continue;
                    }
                    digest.update(canonical_json(&observation)?);
                    output.append(&JournalRecord::from_event(&observation_event(
                        &event,
                        &observation,
                        count.saturating_add(1),
                    )?)?)?;
                    count = count.saturating_add(1);
                }
            }
            _ => bail!("canonical and snapshot journals have different lengths"),
        }
    }
    drop(output);
    drop(tracking_output);
    let manifest = SegmentManifest::build(&output_path, Utc::now())?;
    manifest.write(arguments.output_dir.join("movers.manifest.json"))?;
    let tracking_manifest = SegmentManifest::build(&tracking_path, Utc::now())?;
    tracking_manifest.write(arguments.output_dir.join("tracking.manifest.json"))?;
    let report = MoverReport {
        schema_version: 1,
        source_events_sha256: hash_file(&events_path)?,
        source_snapshots_sha256: hash_file(&snapshots_path)?,
        config_hash: engine.config_hash().0.clone(),
        code_version,
        evaluated_observation_count: evaluated_count,
        observation_count: count,
        persisted_direction_limit: arguments.persist_direction_limit,
        decision_interval_seconds: arguments.decision_interval_seconds,
        sample_bucket_seconds: 1,
        rolling_history_seconds: engine.rolling_history_seconds(),
        peak_retained_samples,
        tracking_frame_count,
        tracked_symbols: tracked_symbols.into_iter().collect(),
        observations_sha256: format!("{:x}", digest.finalize()),
        rankings_sha256: format!("{:x}", ranking_digest.finalize()),
    };
    atomic_write(
        &arguments.output_dir.join("mover-report.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    if let Some(tracking) = latest_tracking {
        atomic_write(
            &arguments.output_dir.join("tracking-roster.json"),
            &serde_json::to_vec_pretty(&tracking)?,
        )?;
    }
    println!("PASS: {count} focused mover observations from {evaluated_count} evaluated");
    println!("OBSERVATIONS_SHA256 {}", report.observations_sha256);
    println!("RANKINGS_SHA256 {}", report.rankings_sha256);
    Ok(())
}

fn compare(arguments: &CompareArguments) -> Result<()> {
    let left: MoverReport = serde_json::from_slice(&fs::read(&arguments.left_report)?)?;
    let right: MoverReport = serde_json::from_slice(&fs::read(&arguments.right_report)?)?;
    if left.config_hash != right.config_hash
        || left.evaluated_observation_count != right.evaluated_observation_count
        || left.observation_count != right.observation_count
        || left.persisted_direction_limit != right.persisted_direction_limit
        || left.decision_interval_seconds != right.decision_interval_seconds
        || left.sample_bucket_seconds != right.sample_bucket_seconds
        || left.rolling_history_seconds != right.rolling_history_seconds
        || left.peak_retained_samples != right.peak_retained_samples
        || left.tracking_frame_count != right.tracking_frame_count
        || left.tracked_symbols != right.tracked_symbols
        || left.rankings_sha256 != right.rankings_sha256
    {
        bail!("mover reports are not deterministically equivalent")
    }
    println!(
        "PASS: {} mover observations match ({})",
        left.observation_count, left.rankings_sha256
    );
    Ok(())
}

fn tracking_event(
    cause: &EventEnvelope,
    tracking: &TrackingUpdate,
    sequence: u64,
) -> Result<EventEnvelope> {
    let event_id = EventId::derived(&format!(
        "mover-tracking-event/{}/{sequence}",
        tracking.trading_session_date
    ));
    Ok(EventEnvelope {
        event_id,
        event_type: "MOVER_TRACKING_UPDATE".to_owned(),
        schema_version: CURRENT_SCHEMA_VERSION,
        session_id: cause.session_id,
        causation_id: Some(cause.event_id),
        correlation_id: cause.correlation_id,
        origin: Origin::Derived(DerivedOrigin {
            producer_component: "tasty6-movers".to_owned(),
            producer_sequence: sequence,
        }),
        decision_timestamp: cause.decision_timestamp,
        config_hash: cause.config_hash.clone(),
        code_version: cause.code_version.clone(),
        payload: serde_json::to_value(tracking)?,
    })
}

fn in_persisted_direction_slice(observation: &MoverObservation, limit: u32) -> bool {
    matches!(
        observation.direction,
        tasty6_movers::MoverDirection::Up | tasty6_movers::MoverDirection::Down
    ) && observation.direction_rank.is_some_and(|rank| rank <= limit)
}

fn ranking_projection(observation: &MoverObservation) -> RankingProjection<'_> {
    RankingProjection {
        symbol: &observation.symbol,
        decision_timestamp: observation.decision_timestamp,
        trading_session_date: &observation.trading_session_date,
        window: &observation.window,
        price: observation.price,
        absolute_return: observation.absolute_return,
        relative_return: observation.relative_return,
        volume_ratio: observation.volume_ratio,
        realized_volatility_change: observation.realized_volatility_change,
        implied_volatility_change: observation.implied_volatility_change,
        direction: observation.direction,
        rank: observation.rank,
        previous_rank: observation.previous_rank,
        rank_velocity: observation.rank_velocity,
        direction_rank: observation.direction_rank,
        previous_direction_rank: observation.previous_direction_rank,
        direction_rank_velocity: observation.direction_rank_velocity,
        rank_persistence: observation.rank_persistence,
        spread_quality: observation.spread_quality,
        data_freshness_ms: observation.data_freshness_ms,
        score: observation.score,
        status: observation.status,
        reason_codes: &observation.reason_codes,
    }
}

fn observation_event(
    cause: &EventEnvelope,
    observation: &MoverObservation,
    sequence: u64,
) -> Result<EventEnvelope> {
    let event_id = EventId::derived(&format!("mover-event/{}", observation.mover_observation_id));
    Ok(EventEnvelope {
        event_id,
        event_type: "MOVER_OBSERVATION".to_owned(),
        schema_version: CURRENT_SCHEMA_VERSION,
        session_id: cause.session_id,
        causation_id: Some(cause.event_id),
        correlation_id: cause.correlation_id,
        origin: Origin::Derived(DerivedOrigin {
            producer_component: "tasty6-movers".to_owned(),
            producer_sequence: sequence,
        }),
        decision_timestamp: observation.decision_timestamp,
        config_hash: observation.config_hash.clone(),
        code_version: observation.code_version.clone(),
        payload: serde_json::to_value(observation)?,
    })
}

fn parse_windows(value: &str) -> Result<Vec<MoverWindow>> {
    value
        .split(',')
        .map(|part| {
            let seconds = part.trim().parse::<u32>()?;
            if seconds == 0 {
                bail!("mover windows must be positive")
            }
            let name = match seconds {
                60 => "1m".to_owned(),
                300 => "5m".to_owned(),
                900 => "15m".to_owned(),
                23_400 => "session".to_owned(),
                other => format!("{other}s"),
            };
            Ok(MoverWindow { name, seconds })
        })
        .collect()
}

fn executable_code_version() -> Result<String> {
    let executable = std::env::current_exe()?;
    Ok(format!(
        "{}+sha256:{}",
        env!("CARGO_PKG_VERSION"),
        hash_file(&executable)?
    ))
}

fn hash_file(path: &Path) -> Result<String> {
    Ok(tasty6_core::sha256_file(path)?)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let partial = path.with_extension("partial");
    fs::write(&partial, bytes)?;
    fs::rename(partial, path)?;
    Ok(())
}
