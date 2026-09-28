use anyhow::{Context, Result, bail};
use clap::Parser;
use journal::EvidenceLedger;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use tasty6_core::{CandidateDisposition, CandidateEvidenceEvent, CandidateId, EventId};
use tasty6_options::{
    CandidateRunInput, CandidateRunOutput, PriceEffect, project_spreads_for_ui, run_candidate_lab,
};
use tasty6_simulation::{SimFillPolicy, SimOrderRequest, spread_order_request};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-candidate-stream",
    about = "Evaluate every fresh point-in-time option frame in the full predictive stream"
)]
struct Cli {
    input_jsonl: PathBuf,
    #[arg(long)]
    output_dir: PathBuf,
    /// Bounded diversified simulation experiments opened from each fully evaluated frame.
    #[arg(long, default_value_t = 8)]
    max_simulation_orders_per_frame: usize,
}

#[derive(Serialize)]
struct StreamReport {
    schema_version: u16,
    status: &'static str,
    input_frames: u64,
    fresh_frames: u64,
    research_only_stale_frames: u64,
    generated_candidates: u64,
    generation_rejections: u64,
    evaluated_candidates: u64,
    promotion_eligible_candidates: u64,
    simulation_orders: u64,
    unconditioned_frames_not_simulated: u64,
    max_simulation_orders_per_frame: usize,
    candidate_outputs_sha256: String,
    fill_policy_version: String,
}

#[allow(clippy::too_many_lines)]
fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.output_dir.exists() {
        bail!("refusing to overwrite candidate-stream output directory")
    }
    if !(1..=100).contains(&cli.max_simulation_orders_per_frame) {
        bail!("--max-simulation-orders-per-frame must be between 1 and 100")
    }
    fs::create_dir_all(&cli.output_dir)?;
    let input_file = fs::File::open(&cli.input_jsonl)?;
    let input_reader = BufReader::new(input_file);
    let output_path = cli.output_dir.join("candidate-outputs.jsonl");
    let partial_path = cli.output_dir.join("candidate-outputs.jsonl.partial");
    let mut output_file = fs::File::create(&partial_path)?;
    let ledger = EvidenceLedger::open(cli.output_dir.join("candidate-ledger.sqlite"))?;
    let fill_policy = fill_policy();
    let mut orders = Vec::new();
    let mut generated = 0_u64;
    let mut generation_rejections = 0_u64;
    let mut evaluated = 0_u64;
    let mut eligible = 0_u64;
    let mut unconditioned_frames = 0_u64;
    let mut input_frames = 0_u64;
    let mut fresh_frames = 0_u64;
    let mut research_only_stale_frames = 0_u64;
    let mut latest = None;
    for line in input_reader.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let input: CandidateRunInput = serde_json::from_str(&line)?;
        input_frames = input_frames.saturating_add(1);
        match input.authority {
            tasty6_options::CandidateInputAuthority::Fresh => {
                fresh_frames = fresh_frames.saturating_add(1);
            }
            tasty6_options::CandidateInputAuthority::ResearchOnlyStale => {
                research_only_stale_frames = research_only_stale_frames.saturating_add(1);
            }
        }
        let result = run_candidate_lab(&input)?;
        let selected = if input.mover_observation_id.is_some() {
            select_simulation_candidates(&result, cli.max_simulation_orders_per_frame)
        } else {
            unconditioned_frames = unconditioned_frames.saturating_add(1);
            BTreeSet::new()
        };
        persist_candidate_evidence(&ledger, &input, &result, &selected)?;
        orders.extend(simulation_orders(&input, &result, &selected, &fill_policy)?);
        generated = generated.saturating_add(to_u64(result.generation.candidates.len()));
        generation_rejections =
            generation_rejections.saturating_add(to_u64(result.generation.rejections.len()));
        evaluated = evaluated.saturating_add(to_u64(result.evaluations.len()));
        eligible = eligible.saturating_add(to_u64(result.rankings.eligible_candidate_ids.len()));
        serde_json::to_writer(&mut output_file, &result)?;
        output_file.write_all(b"\n")?;
        latest = Some((input, result));
    }
    output_file.sync_all()?;
    drop(output_file);
    fs::rename(partial_path, &output_path)?;
    let (latest_input, latest_output) = latest.context("candidate stream produced no output")?;
    let ui = project_spreads_for_ui(
        latest_input.prediction_id,
        latest_input.snapshot_id,
        &latest_output,
        "RESEARCH_CONTROL_NO_ACCEPTED_FORECAST",
    )?;
    atomic_write(
        &cli.output_dir.join("latest-spreads-ui.json"),
        &serde_json::to_vec_pretty(&ui)?,
    )?;
    atomic_write(
        &cli.output_dir.join("simulation-input.json"),
        &serde_json::to_vec_pretty(&serde_json::json!({
            "policy": fill_policy,
            "orders": orders,
        }))?,
    )?;
    let report = StreamReport {
        schema_version: 1,
        status: "FULL_CANDIDATE_STREAM_COMPLETE",
        input_frames,
        fresh_frames,
        research_only_stale_frames,
        generated_candidates: generated,
        generation_rejections,
        evaluated_candidates: evaluated,
        promotion_eligible_candidates: eligible,
        simulation_orders: to_u64(orders.len()),
        unconditioned_frames_not_simulated: unconditioned_frames,
        max_simulation_orders_per_frame: cli.max_simulation_orders_per_frame,
        candidate_outputs_sha256: hash_file(&output_path)?,
        fill_policy_version: fill_policy.policy_version,
    };
    atomic_write(
        &cli.output_dir.join("candidate-stream-report.json"),
        &serde_json::to_vec_pretty(&report)?,
    )?;
    println!("PASS: full candidate stream evaluated");
    println!("FRAMES {}", report.input_frames);
    println!("CANDIDATES {}", report.generated_candidates);
    println!("SIMULATION_ORDERS {}", report.simulation_orders);
    println!(
        "PROMOTION_ELIGIBLE {}",
        report.promotion_eligible_candidates
    );
    Ok(())
}

fn fill_policy() -> SimFillPolicy {
    SimFillPolicy {
        policy_version: "conservative_natural_side_v1".to_owned(),
        acknowledgement_latency_ms: 10,
        minimum_fill_latency_ms: 25,
        maximum_quote_age_ms: 2_000,
        slippage_micros_per_leg: 5_000,
        commission_micros_per_contract: 650_000,
        fixed_order_fee_micros: 100_000,
        liquidity_participation_bps: 1_000,
        maximum_units_per_quote: 10,
        maximum_order_quantity: 10,
    }
}

fn simulation_orders(
    input: &CandidateRunInput,
    output: &CandidateRunOutput,
    selected: &BTreeSet<CandidateId>,
    policy: &SimFillPolicy,
) -> Result<Vec<SimOrderRequest>> {
    if selected.is_empty() {
        return Ok(Vec::new());
    }
    let mover_id = input
        .mover_observation_id
        .context("simulation order requires causal mover-observation lineage")?;
    Ok(output
        .generation
        .candidates
        .iter()
        .filter(|candidate| selected.contains(&candidate.candidate_id))
        .map(|candidate| {
            let slippage = policy.slippage_micros_per_leg.saturating_mul(2);
            let limit = match candidate.price_effect {
                PriceEffect::Debit => candidate.entry_price_micros.saturating_add(slippage),
                PriceEffect::Credit => candidate.entry_price_micros.saturating_sub(slippage),
            }
            .max(1);
            spread_order_request(
                candidate,
                mover_id,
                input.decision_timestamp,
                1,
                limit,
                60_000,
                &policy.policy_version,
            )
        })
        .collect())
}

fn select_simulation_candidates(
    output: &CandidateRunOutput,
    maximum: usize,
) -> BTreeSet<CandidateId> {
    let mut selected = BTreeSet::new();
    for kind in [
        tasty6_options::SpreadKind::BullCallDebit,
        tasty6_options::SpreadKind::BullPutCredit,
        tasty6_options::SpreadKind::BearPutDebit,
        tasty6_options::SpreadKind::BearCallCredit,
        tasty6_options::SpreadKind::CallCalendarDebit,
        tasty6_options::SpreadKind::PutCalendarDebit,
        tasty6_options::SpreadKind::IronCondor,
        tasty6_options::SpreadKind::IronButterfly,
        tasty6_options::SpreadKind::CallButterfly,
        tasty6_options::SpreadKind::PutButterfly,
    ] {
        if let Some(evaluation) = output
            .evaluations
            .iter()
            .filter(|evaluation| evaluation.candidate.kind == kind)
            .max_by(|left, right| {
                (left.probability_target - left.probability_stop)
                    .total_cmp(&(right.probability_target - right.probability_stop))
                    .then_with(|| {
                        left.expected_pnl_micros
                            .total_cmp(&right.expected_pnl_micros)
                    })
                    .then_with(|| {
                        right
                            .candidate
                            .candidate_id
                            .cmp(&left.candidate.candidate_id)
                    })
            })
        {
            selected.insert(evaluation.candidate.candidate_id);
        }
    }
    let metric_leaders = [
        output.evaluations.iter().max_by(|left, right| {
            left.expected_pnl_micros
                .total_cmp(&right.expected_pnl_micros)
        }),
        output.evaluations.iter().max_by(|left, right| {
            left.expected_return_on_risk
                .total_cmp(&right.expected_return_on_risk)
        }),
        output.evaluations.iter().max_by(|left, right| {
            left.downside_adjusted_expectancy
                .unwrap_or(f64::NEG_INFINITY)
                .total_cmp(
                    &right
                        .downside_adjusted_expectancy
                        .unwrap_or(f64::NEG_INFINITY),
                )
        }),
        output.evaluations.iter().min_by_key(|evaluation| {
            (
                evaluation.candidate.max_loss_micros,
                evaluation.candidate.candidate_id,
            )
        }),
    ];
    for evaluation in metric_leaders.into_iter().flatten() {
        selected.insert(evaluation.candidate.candidate_id);
    }
    for evaluation in &output.evaluations {
        if selected.len() >= maximum {
            break;
        }
        selected.insert(evaluation.candidate.candidate_id);
    }
    selected.into_iter().take(maximum).collect()
}

fn persist_candidate_evidence(
    ledger: &EvidenceLedger,
    input: &CandidateRunInput,
    output: &CandidateRunOutput,
    selected_for_simulation: &BTreeSet<CandidateId>,
) -> Result<()> {
    let rejected = output
        .rankings
        .rejected
        .iter()
        .map(|row| (row.candidate_id, row.reason_codes.clone()))
        .collect::<BTreeMap<_, _>>();
    for candidate in &output.generation.candidates {
        ledger.apply_candidate_event(&candidate_event(
            candidate.candidate_id,
            input,
            CandidateDisposition::Generated,
            Vec::new(),
            &input.generation_config.generator_version,
        ))?;
        let (disposition, reasons) = if selected_for_simulation.contains(&candidate.candidate_id) {
            (
                CandidateDisposition::SelectedForSimulation,
                if output
                    .rankings
                    .eligible_candidate_ids
                    .contains(&candidate.candidate_id)
                {
                    Vec::new()
                } else {
                    vec!["SIMULATION_ONLY_NOT_PROMOTION_ELIGIBLE".to_owned()]
                },
            )
        } else {
            (
                CandidateDisposition::Filtered,
                rejected
                    .get(&candidate.candidate_id)
                    .cloned()
                    .unwrap_or_else(|| vec!["NOT_ELIGIBLE_UNDER_RANKING_POLICY".to_owned()]),
            )
        };
        ledger.apply_candidate_event(&candidate_event(
            candidate.candidate_id,
            input,
            disposition,
            reasons,
            &input.ranking_policy.policy_version,
        ))?;
    }
    Ok(())
}

fn candidate_event(
    candidate_id: CandidateId,
    input: &CandidateRunInput,
    disposition: CandidateDisposition,
    reason_codes: Vec<String>,
    policy_version: &str,
) -> CandidateEvidenceEvent {
    CandidateEvidenceEvent {
        event_id: EventId::derived(&format!(
            "candidate/{candidate_id}/{disposition:?}/{policy_version}"
        )),
        candidate_id,
        prediction_id: input.prediction_id,
        snapshot_id: input.snapshot_id,
        disposition,
        reason_codes,
        policy_version: policy_version.to_owned(),
        decided_at: input.decision_timestamp,
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if path.exists() {
        bail!("refusing to overwrite {}", path.display())
    }
    let partial = path.with_extension("partial");
    fs::write(&partial, bytes)?;
    fs::rename(partial, path)?;
    Ok(())
}

fn hash_file(path: &Path) -> Result<String> {
    Ok(tasty6_core::sha256_file(path)?)
}

fn to_u64(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}
