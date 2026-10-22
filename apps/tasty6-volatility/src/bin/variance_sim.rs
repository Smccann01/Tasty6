use anyhow::{Context, Result, bail};
use clap::Parser;
use journal::EvidenceLedger;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_core::{CandidateVolatilityEvidenceEvent, EventId};
use tasty6_options::{CandidateRunInput, CandidateRunOutput, run_candidate_lab};
use tasty6_structure::StructureState;
use tasty6_variance::{
    StrategyExpression, StrategyExpressionDecision, VariancePermission, supported_spread_kinds,
};
use tasty6_volatility::{VolSurfaceSnapshot, VolatilityState};

#[derive(Debug, Parser)]
#[command(name = "tasty6-variance-sim")]
#[command(about = "Apply a volatility expression to the existing defined-risk SIM candidate lab")]
struct Arguments {
    candidate_input: PathBuf,
    volatility_report: PathBuf,
    #[arg(long)]
    output: PathBuf,
    /// Optional rebuildable evidence ledger receiving immutable candidate/volatility joins.
    #[arg(long)]
    evidence_ledger: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VolatilityDecisionReport {
    authority: String,
    surface: VolSurfaceSnapshot,
    volatility_state: VolatilityState,
    structure_state: Option<StructureState>,
    variance_permission: VariancePermission,
    strategy_expression: Option<StrategyExpressionDecision>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct VarianceSimReport {
    schema_version: u16,
    authority: &'static str,
    source_volatility_authority: String,
    permission_id: tasty6_core::VariancePermissionId,
    expression: StrategyExpression,
    enabled_structure_kinds: Vec<String>,
    candidate_volatility_events: Vec<CandidateVolatilityEvidenceEvent>,
    candidate_output: CandidateRunOutput,
}

#[allow(clippy::too_many_lines)]
fn main() -> Result<()> {
    let arguments = Arguments::parse();
    if arguments.output.exists() {
        bail!("refusing to overwrite variance SIM output")
    }
    let mut candidate_input: CandidateRunInput = read_json(&arguments.candidate_input)?;
    let volatility: VolatilityDecisionReport = read_json(&arguments.volatility_report)?;
    if volatility.authority != "REPLAY_SHADOW_SIM_ONLY_NO_BROKER_WRITE_AUTHORITY" {
        bail!("volatility report has unexpected authority")
    }
    let expression = volatility
        .strategy_expression
        .as_ref()
        .context("volatility report has no strategy expression")?;
    if volatility.volatility_state.underlying_symbol
        != candidate_input.scenario_set.underlying_symbol
        || volatility.surface.source_snapshot_id != candidate_input.snapshot_id
        || expression.prediction_id != candidate_input.prediction_id
    {
        bail!("volatility and candidate lineage do not match")
    }
    if expression.expression == StrategyExpression::DefinedRiskShortVariance
        && !volatility.variance_permission.allow_short_variance
    {
        bail!("short-variance expression lacks short-variance permission")
    }
    if expression.expression == StrategyExpression::LongConvexity
        && !volatility.variance_permission.allow_long_variance
    {
        bail!("long-variance expression lacks long-variance permission")
    }
    let enabled = supported_spread_kinds(expression);
    if enabled.is_empty() {
        bail!("expression has no currently supported atomic candidate structure")
    }
    candidate_input
        .generation_config
        .enabled_kinds
        .clone_from(&enabled);
    let candidate_output = run_candidate_lab(&candidate_input)?;
    let data_tier = serde_json::to_value(volatility.surface.data_tier)?
        .as_str()
        .unwrap_or("UNKNOWN")
        .to_owned();
    let candidate_volatility_events = candidate_output
        .generation
        .candidates
        .iter()
        .map(|candidate| CandidateVolatilityEvidenceEvent {
            event_id: EventId::derived(&format!(
                "candidate-volatility/{}/{}/{}",
                candidate.candidate_id,
                volatility.volatility_state.volatility_state_id,
                volatility.variance_permission.permission_id
            )),
            candidate_id: candidate.candidate_id,
            prediction_id: candidate.prediction_id,
            source_snapshot_id: volatility.surface.source_snapshot_id,
            surface_id: volatility.surface.surface_id,
            volatility_state_id: volatility.volatility_state.volatility_state_id,
            structure_state_id: volatility
                .structure_state
                .as_ref()
                .map(|state| state.structure_state_id),
            variance_permission_id: volatility.variance_permission.permission_id,
            data_tier: data_tier.clone(),
            authority: "SIM_CANDIDATE_ONLY_NO_BROKER_WRITE_AUTHORITY".to_owned(),
            policy_version: expression.selector_version.clone(),
            attached_at: expression.evaluated_at,
        })
        .collect::<Vec<_>>();
    if let Some(path) = &arguments.evidence_ledger {
        let ledger = EvidenceLedger::open(path)?;
        for event in &candidate_volatility_events {
            ledger.apply_candidate_volatility_event(event)?;
        }
    }
    let report = VarianceSimReport {
        schema_version: 1,
        authority: "SIM_CANDIDATE_ONLY_NO_BROKER_WRITE_AUTHORITY",
        source_volatility_authority: volatility.authority,
        permission_id: volatility.variance_permission.permission_id,
        expression: expression.expression,
        enabled_structure_kinds: enabled
            .iter()
            .map(|kind| kind.as_label().to_owned())
            .collect(),
        candidate_volatility_events,
        candidate_output,
    };
    atomic_write(&arguments.output, &serde_json::to_vec_pretty(&report)?)?;
    println!(
        "variance SIM candidates: generated={} eligible={} expression={:?} | {}",
        report.candidate_output.generation.candidates.len(),
        report
            .candidate_output
            .rankings
            .eligible_candidate_ids
            .len(),
        report.expression,
        arguments.output.display()
    );
    Ok(())
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    serde_json::from_slice(
        &fs::read(path).with_context(|| format!("cannot read {}", path.display()))?,
    )
    .with_context(|| format!("{} is invalid", path.display()))
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, bytes)?;
    fs::rename(temporary, path)?;
    Ok(())
}
