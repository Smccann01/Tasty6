use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_core::ConfigHash;
use tasty6_wave::{
    BinaryModelMetrics, FactorResidualArtifact, FactorResidualExample, FrozenCampaign,
    GbdtArtifact, GbdtTrainingPolicy, LogisticArtifact, LogisticTrainingPolicy, ModelExample,
    OpportunityResult, QualificationPolicy, QualificationReport, SpecialistTarget, WaveActivation,
    WaveLabelPolicy, WaveLabelRequest, WaveOutcome, WavePriceSample, compile_factor_residuals,
    evaluate_binary_model, infer_gbdt, infer_logistic, issue_governed_activation, label_wave,
    qualify_campaign, train_gbdt_challenger, train_logistic_control,
};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-wave-research",
    about = "Compile labels, challengers, residuals, and Wave Trader qualification evidence"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Produce one future-derived replay label.
    Label {
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Compile horizon-specific factor residual corrections.
    CompileResiduals {
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long, default_value_t = 20)]
        minimum_samples: u64,
    },
    /// Train logistic controls and GBDT challengers on a chronological partition.
    TrainSpecialist {
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Compare the control and Wave Trader on identical chronological opportunities.
    Qualify {
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Create a content-bound SIM activation from an eligible report; no bypass is available.
    Activate {
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
}

#[derive(Debug, Deserialize)]
struct LabelInput {
    request: WaveLabelRequest,
    samples: Vec<WavePriceSample>,
}

#[derive(Debug, Deserialize)]
struct ResidualInput {
    examples: Vec<FactorResidualExample>,
    trained_through: DateTime<Utc>,
    config_hash: ConfigHash,
    artifact_version: String,
}

#[derive(Debug, Deserialize)]
struct SpecialistInput {
    model_id_prefix: String,
    target: SpecialistTarget,
    feature_names: Vec<String>,
    training_examples: Vec<ModelExample>,
    holdout_examples: Vec<ModelExample>,
    trained_through: DateTime<Utc>,
    config_hash: ConfigHash,
}

#[derive(Debug, Serialize)]
struct SpecialistReport {
    partition: String,
    logistic: LogisticArtifact,
    logistic_holdout: BinaryModelMetrics,
    gbdt: GbdtArtifact,
    gbdt_holdout: BinaryModelMetrics,
    disposition: String,
    authority: String,
}

#[derive(Debug, Deserialize)]
struct QualificationInput {
    campaign: FrozenCampaign,
    outcomes: Vec<OpportunityResult>,
}

#[derive(Debug, Deserialize)]
struct ActivationInput {
    campaign: FrozenCampaign,
    report: QualificationReport,
    activated_at: DateTime<Utc>,
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Label { input, output } => {
            let input: LabelInput = read_json(&input)?;
            let outcome: WaveOutcome =
                label_wave(&input.request, &input.samples, &WaveLabelPolicy::default())?;
            write_new_json(&output, &outcome)?;
        }
        Command::CompileResiduals {
            input,
            output,
            minimum_samples,
        } => {
            let input: ResidualInput = read_json(&input)?;
            let artifact: FactorResidualArtifact = compile_factor_residuals(
                &input.examples,
                input.trained_through,
                minimum_samples,
                input.config_hash,
                input.artifact_version,
            )?;
            write_new_json(&output, &artifact)?;
        }
        Command::TrainSpecialist { input, output } => {
            let input: SpecialistInput = read_json(&input)?;
            if input.holdout_examples.is_empty()
                || input
                    .holdout_examples
                    .iter()
                    .any(|row| row.observed_at <= input.trained_through)
            {
                bail!("holdout must be non-empty and strictly later than the training cutoff")
            }
            let logistic = train_logistic_control(
                format!("{}-logistic", input.model_id_prefix),
                input.target.clone(),
                input.feature_names.clone(),
                &input.training_examples,
                input.trained_through,
                input.config_hash.clone(),
                &LogisticTrainingPolicy::default(),
            )?;
            let gbdt = train_gbdt_challenger(
                format!("{}-gbdt", input.model_id_prefix),
                input.target,
                input.feature_names,
                &input.training_examples,
                input.trained_through,
                input.config_hash,
                &GbdtTrainingPolicy::default(),
            )?;
            let logistic_holdout = evaluate_binary_model(&input.holdout_examples, |features| {
                infer_logistic(&logistic, features)
            })?;
            let gbdt_holdout = evaluate_binary_model(&input.holdout_examples, |features| {
                infer_gbdt(&gbdt, features)
            })?;
            let disposition = if gbdt_holdout.brier_score < logistic_holdout.brier_score {
                "GBDT_CHALLENGER_BETTER_ON_HOLDOUT_NOT_PROMOTED"
            } else {
                "LOGISTIC_CONTROL_RETAINED"
            };
            write_new_json(
                &output,
                &SpecialistReport {
                    partition: "TRAIN_AT_OR_BEFORE_CUTOFF_HOLDOUT_STRICTLY_AFTER".to_owned(),
                    logistic,
                    logistic_holdout,
                    gbdt,
                    gbdt_holdout,
                    disposition: disposition.to_owned(),
                    authority: "RESEARCH_COMPARISON_NO_PROMOTION_AUTHORITY".to_owned(),
                },
            )?;
        }
        Command::Qualify { input, output } => {
            let input: QualificationInput = read_json(&input)?;
            let report: QualificationReport = qualify_campaign(
                &input.campaign,
                &input.outcomes,
                &QualificationPolicy::default(),
            )?;
            write_new_json(&output, &report)?;
        }
        Command::Activate { input, output } => {
            let input: ActivationInput = read_json(&input)?;
            let activation: WaveActivation =
                issue_governed_activation(&input.campaign, &input.report, input.activated_at)?;
            write_new_json(&output, &activation)?;
        }
    }
    println!("PASS: Wave Trader research artifact written");
    Ok(())
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_slice(
        &fs::read(path).with_context(|| format!("read research input {}", path.display()))?,
    )
    .with_context(|| format!("decode research input {}", path.display()))
}

fn write_new_json(path: &Path, value: &impl Serialize) -> Result<()> {
    if path.exists() {
        bail!("refusing to overwrite research output")
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    let mut output = options.open(path)?;
    serde_json::to_writer_pretty(&mut output, value)?;
    Ok(())
}
