use anyhow::{Context, Result, bail};
use clap::Parser;
use journal::EvidenceLedger;
use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use tasty6_core::{CandidateDisposition, CandidateEvidenceEvent, CandidateId, EventId};
use tasty6_options::{CandidateRunInput, PriceEffect, project_spreads_for_ui, run_candidate_lab};
use tasty6_simulation::{SimFillPolicy, spread_order_request};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-candidates",
    about = "Generate, evaluate, and rank bounded two-leg spread candidates from frozen inputs"
)]
struct Arguments {
    #[arg(long)]
    input: PathBuf,
    #[arg(long)]
    output: Option<PathBuf>,
    /// Optional authoritative `spreads[]` UI fragment; never supplies fixture/default data.
    #[arg(long)]
    ui_output: Option<PathBuf>,
    /// Rebuildable `SQLite` evidence projection receiving immutable candidate lifecycle events.
    #[arg(long)]
    ledger: Option<PathBuf>,
    /// Optional Build 7 input containing every generated spread as an independent simulation
    /// experiment. Requires mover lineage from the prediction stream.
    #[arg(long)]
    simulation_input_output: Option<PathBuf>,
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    let input_file = fs::File::open(&arguments.input)
        .with_context(|| format!("read candidate input {}", arguments.input.display()))?;
    let input: CandidateRunInput = serde_json::from_reader(BufReader::new(input_file))
        .with_context(|| format!("decode candidate input {}", arguments.input.display()))?;
    let output = run_candidate_lab(&input).context("run deterministic spread candidate lab")?;
    if let Some(path) = &arguments.ledger {
        persist_candidate_evidence(path, &input, &output)?;
    }
    if let Some(path) = &arguments.simulation_input_output {
        publish_simulation_input(path, &input, &output)?;
    }
    let encoded = serde_json::to_vec_pretty(&output).context("encode candidate output")?;
    if let Some(path) = &arguments.ui_output {
        let projection = project_spreads_for_ui(
            input.prediction_id,
            input.snapshot_id,
            &output,
            "RESEARCH_CONTROL_NO_ACCEPTED_FORECAST",
        )
        .context("project eligible spread evidence for UI")?;
        let ui_encoded =
            serde_json::to_vec_pretty(&projection).context("encode candidate UI projection")?;
        publish_atomically(path, &ui_encoded)?;
    }
    if let Some(path) = &arguments.output {
        publish_atomically(path, &encoded)?;
        println!("Tasty 6 spread candidate lab: PASS");
        println!("  generated: {}", output.generation.candidates.len());
        println!(
            "  rejected at generation: {}",
            output.generation.rejections.len()
        );
        println!("  evaluated: {}", output.evaluations.len());
        println!(
            "  ranking eligible: {}",
            output.rankings.eligible_candidate_ids.len()
        );
        println!("  output: {}", path.display());
        if let Some(path) = &arguments.ui_output {
            println!("  UI fragment: {}", path.display());
        }
    } else {
        println!(
            "{}",
            String::from_utf8(encoded).context("JSON output is not UTF-8")?
        );
    }
    Ok(())
}

fn publish_simulation_input(
    path: &Path,
    input: &CandidateRunInput,
    output: &tasty6_options::CandidateRunOutput,
) -> Result<()> {
    let mover_id = input
        .mover_observation_id
        .context("simulation input requires causal mover-observation lineage")?;
    let fill_policy = SimFillPolicy {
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
    };
    let orders = output
        .generation
        .candidates
        .iter()
        .map(|candidate| {
            let slippage = fill_policy.slippage_micros_per_leg.saturating_mul(2);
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
                &fill_policy.policy_version,
            )
        })
        .collect::<Vec<_>>();
    let document = serde_json::json!({
        "policy": fill_policy,
        "orders": orders,
    });
    publish_atomically(path, &serde_json::to_vec_pretty(&document)?)
}

fn publish_atomically(path: &Path, bytes: &[u8]) -> Result<()> {
    if path.exists() {
        bail!(
            "refusing to overwrite candidate evidence: {}",
            path.display()
        );
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if !parent.exists() {
        bail!("output parent does not exist: {}", parent.display());
    }
    let file_name = path
        .file_name()
        .context("output path has no file name")?
        .to_string_lossy();
    let temporary = parent.join(format!(".{file_name}.partial"));
    fs::write(&temporary, bytes)
        .with_context(|| format!("write temporary output {}", temporary.display()))?;
    fs::rename(&temporary, path).with_context(|| format!("publish output {}", path.display()))?;
    Ok(())
}

fn persist_candidate_evidence(
    path: &Path,
    input: &tasty6_options::CandidateRunInput,
    output: &tasty6_options::CandidateRunOutput,
) -> Result<()> {
    let ledger = EvidenceLedger::open(path)?;
    let rejected = output
        .rankings
        .rejected
        .iter()
        .map(|row| (row.candidate_id, row.reason_codes.clone()))
        .collect::<std::collections::BTreeMap<_, _>>();
    for candidate in &output.generation.candidates {
        let generated = candidate_event(
            candidate.candidate_id,
            input,
            CandidateDisposition::Generated,
            Vec::new(),
            &input.generation_config.generator_version,
        );
        ledger.apply_candidate_event(&generated)?;
        let (disposition, reasons) = if output
            .rankings
            .eligible_candidate_ids
            .contains(&candidate.candidate_id)
        {
            (CandidateDisposition::SelectedForSimulation, Vec::new())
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
    for rejection in &output.generation.rejections {
        let candidate_id = CandidateId::derived(&format!(
            "rejected/{}/{}/{}/{:?}",
            input.prediction_id, rejection.first_symbol, rejection.second_symbol, rejection.kind
        ));
        ledger.apply_candidate_event(&candidate_event(
            candidate_id,
            input,
            CandidateDisposition::Filtered,
            rejection.reason_codes.clone(),
            &input.generation_config.generator_version,
        ))?;
    }
    Ok(())
}

fn candidate_event(
    candidate_id: CandidateId,
    input: &tasty6_options::CandidateRunInput,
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
