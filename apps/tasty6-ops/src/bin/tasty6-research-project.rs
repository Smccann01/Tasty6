use anyhow::{Context, Result, bail};
use clap::Parser;
use journal::JournalReader;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use tasty6_core::{CandidateId, PredictionId};
use tasty6_options::{CandidateRunOutput, PriceEffect, SpreadCandidate};
use tasty6_platform::{ResearchObservation, ResearchPopulation};
use tasty6_positions::{PositionStatus, PositionUpdate};
use tasty6_simulation::ReconstructedExecution;

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-research-project",
    about = "Project immutable pipeline evidence into the Build 10 research population ledger"
)]
struct Cli {
    #[arg(long)]
    predictions_journal: PathBuf,
    #[arg(long)]
    candidate_output: PathBuf,
    #[arg(long)]
    simulation_report: PathBuf,
    #[arg(long)]
    position_updates_journal: PathBuf,
    #[arg(long)]
    output: PathBuf,
}

#[derive(Debug, Deserialize)]
struct SimulationReport {
    reconstructions: Vec<ReconstructedExecution>,
}

#[derive(Clone)]
struct PredictionContext {
    model_version: String,
    horizon_seconds: u32,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.output.exists() {
        bail!("refusing to overwrite research population ledger")
    }
    let predictions = predictions(&cli.predictions_journal)?;
    let final_pnl = final_position_pnl(&cli.position_updates_journal)?;
    let parent = cli.output.parent().context("output path has no parent")?;
    fs::create_dir_all(parent)?;
    let partial = cli.output.with_extension("partial");
    let mut output = BufWriter::new(fs::File::create(&partial)?);
    let mut observation_count = 0_u64;
    for (prediction_id, context) in &predictions {
        write_observation(
            &mut output,
            &row(
                format!("prediction/{prediction_id}"),
                ResearchPopulation::DeclaredPrediction,
                context,
                None,
                None,
                None,
                None,
                None,
            ),
        )?;
        observation_count = observation_count.saturating_add(1);
    }
    let candidates = project_candidates(
        &cli.candidate_output,
        &predictions,
        &mut output,
        &mut observation_count,
    )?;
    let simulation: SimulationReport =
        serde_json::from_reader(BufReader::new(fs::File::open(&cli.simulation_report)?))?;
    for execution in &simulation.reconstructions {
        let candidate = candidates
            .get(&execution.candidate_id)
            .context("execution references an unknown candidate")?;
        let context = predictions
            .get(&execution.prediction_id)
            .context("execution references an unknown prediction")?;
        write_observation(
            &mut output,
            &row(
                format!("simulation/{}", execution.order_id),
                ResearchPopulation::SimulationSelected,
                context,
                Some(candidate.generator_version.clone()),
                final_pnl.get(&execution.candidate_id).copied(),
                Some(candidate.max_loss_micros),
                actual_entry_slippage(candidate, execution)?,
                Some(execution.commission_and_fees_micros),
            ),
        )?;
        observation_count = observation_count.saturating_add(1);
    }
    output.flush()?;
    output.get_ref().sync_all()?;
    drop(output);
    fs::rename(partial, &cli.output)?;
    println!("PASS: Build 10 research population ledger projected");
    println!("OBSERVATIONS {observation_count}");
    Ok(())
}

fn project_candidates(
    path: &Path,
    predictions: &BTreeMap<PredictionId, PredictionContext>,
    output: &mut impl Write,
    observation_count: &mut u64,
) -> Result<BTreeMap<CandidateId, SpreadCandidate>> {
    let mut candidates = BTreeMap::new();
    if path
        .extension()
        .is_some_and(|extension| extension == "jsonl")
    {
        for line in BufReader::new(fs::File::open(path)?).lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let run: CandidateRunOutput = serde_json::from_str(&line)?;
            project_candidate_run(run, predictions, output, observation_count, &mut candidates)?;
        }
    } else {
        let run: CandidateRunOutput =
            serde_json::from_reader(BufReader::new(fs::File::open(path)?))?;
        project_candidate_run(run, predictions, output, observation_count, &mut candidates)?;
    }
    Ok(candidates)
}

fn project_candidate_run(
    run: CandidateRunOutput,
    predictions: &BTreeMap<PredictionId, PredictionContext>,
    output: &mut impl Write,
    observation_count: &mut u64,
    candidates: &mut BTreeMap<CandidateId, SpreadCandidate>,
) -> Result<()> {
    let rejected = run
        .rankings
        .rejected
        .into_iter()
        .map(|item| item.candidate_id)
        .collect::<BTreeSet<_>>();
    for candidate in run.generation.candidates {
        let context = predictions
            .get(&candidate.prediction_id)
            .context("candidate references an unknown prediction")?;
        write_observation(
            output,
            &row(
                format!("candidate/{}", candidate.candidate_id),
                ResearchPopulation::CandidateGenerated,
                context,
                Some(candidate.generator_version.clone()),
                None,
                Some(candidate.max_loss_micros),
                None,
                None,
            ),
        )?;
        *observation_count = observation_count.saturating_add(1);
        if rejected.contains(&candidate.candidate_id) {
            write_observation(
                output,
                &row(
                    format!("candidate-rejected/{}", candidate.candidate_id),
                    ResearchPopulation::RejectedAbstainedExpired,
                    context,
                    Some(candidate.generator_version.clone()),
                    None,
                    Some(candidate.max_loss_micros),
                    None,
                    None,
                ),
            )?;
            *observation_count = observation_count.saturating_add(1);
        }
        let candidate_id = candidate.candidate_id;
        if candidates.insert(candidate_id, candidate).is_some() {
            bail!("candidate output contains duplicate candidate ID {candidate_id}")
        }
    }
    Ok(())
}

fn write_observation(output: &mut impl Write, observation: &ResearchObservation) -> Result<()> {
    serde_json::to_writer(&mut *output, observation)?;
    output.write_all(b"\n")?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn row(
    observation_id: String,
    population: ResearchPopulation,
    context: &PredictionContext,
    playbook_version: Option<String>,
    after_cost_pnl_micros: Option<i64>,
    maximum_loss_micros: Option<i64>,
    slippage_micros: Option<i64>,
    fees_micros: Option<i64>,
) -> ResearchObservation {
    ResearchObservation {
        observation_id,
        population,
        model_version: context.model_version.clone(),
        horizon_seconds: context.horizon_seconds,
        playbook_version,
        regime: None,
        after_cost_pnl_micros,
        maximum_loss_micros,
        slippage_micros,
        fees_micros,
    }
}

fn predictions(path: &Path) -> Result<BTreeMap<PredictionId, PredictionContext>> {
    let mut reader = JournalReader::open(path)?;
    let mut output = BTreeMap::new();
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if event.event_type != "PREDICTION" {
            continue;
        }
        let prediction_id = serde_json::from_value(
            event
                .payload
                .get("prediction_id")
                .cloned()
                .context("prediction ID missing")?,
        )?;
        output.insert(
            prediction_id,
            PredictionContext {
                model_version: event
                    .payload
                    .get("model_version")
                    .and_then(serde_json::Value::as_str)
                    .context("model version missing")?
                    .to_owned(),
                horizon_seconds: u32::try_from(
                    event
                        .payload
                        .get("horizon_seconds")
                        .and_then(serde_json::Value::as_u64)
                        .context("horizon missing")?,
                )?,
            },
        );
    }
    Ok(output)
}

fn final_position_pnl(path: &Path) -> Result<BTreeMap<CandidateId, i64>> {
    let mut reader = JournalReader::open(path)?;
    let mut output = BTreeMap::new();
    while let Some(record) = reader.read_next()? {
        let event = record.to_event()?;
        if event.event_type == "SIMULATION_POSITION_UPDATE" {
            let update: PositionUpdate = serde_json::from_value(event.payload)?;
            if update.position.status == PositionStatus::Closed {
                output.insert(
                    update.position.candidate_id,
                    update.decision.after_cost_pnl_micros,
                );
            }
        }
    }
    Ok(output)
}

fn actual_entry_slippage(
    candidate: &SpreadCandidate,
    execution: &ReconstructedExecution,
) -> Result<Option<i64>> {
    if execution.filled_quantity == 0 {
        return Ok(None);
    }
    let gross_magnitude = candidate
        .entry_price_micros
        .checked_mul(i64::from(candidate.multiplier))
        .and_then(|value| value.checked_mul(i64::from(execution.filled_quantity)))
        .context("expected entry value overflowed")?;
    let expected_signed_gross = match candidate.price_effect {
        PriceEffect::Debit => gross_magnitude
            .checked_neg()
            .context("expected debit entry overflowed")?,
        PriceEffect::Credit => gross_magnitude,
    };
    let actual_signed_gross = execution
        .signed_cash_flow_micros
        .checked_add(execution.commission_and_fees_micros)
        .context("actual entry value overflowed")?;
    Ok(Some(
        expected_signed_gross.saturating_sub(actual_signed_gross),
    ))
}
