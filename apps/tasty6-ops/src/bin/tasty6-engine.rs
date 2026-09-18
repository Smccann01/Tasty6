use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum Mode {
    Simulation,
}

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-engine",
    about = "Build 9 full-simulation evidence assembler"
)]
struct Cli {
    #[arg(long, value_enum)]
    mode: Mode,
    #[arg(long)]
    input: PathBuf,
    #[arg(long)]
    output: PathBuf,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct StageArtifact {
    stage: String,
    path: PathBuf,
    sha256: String,
    event_count: u64,
}

#[derive(Clone, Debug, Deserialize)]
struct EngineInput {
    session_id: String,
    expected_observations: u64,
    actual_observations: u64,
    missing_observations: u64,
    reconstructable_pnl: bool,
    artifacts: Vec<StageArtifact>,
}

#[derive(Serialize)]
struct EngineReport {
    schema_version: u16,
    status: &'static str,
    session_id: String,
    expected_observations: u64,
    actual_observations: u64,
    missing_observations: u64,
    reconstructable_pnl: bool,
    artifacts: Vec<StageArtifact>,
    evidence_bundle_sha256: String,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.mode != Mode::Simulation {
        bail!("only simulation mode exists before controlled live operation")
    }
    if cli.output.exists() {
        bail!("refusing to overwrite engine report")
    }
    let input: EngineInput = serde_json::from_slice(&fs::read(&cli.input)?)?;
    validate(&input)?;
    let mut bundle = Vec::new();
    for artifact in &input.artifacts {
        bundle.extend_from_slice(artifact.stage.as_bytes());
        bundle.extend_from_slice(artifact.sha256.as_bytes());
    }
    let report = EngineReport {
        schema_version: 1,
        status: "BUILD_9_FULL_SIMULATION_EVIDENCE_COMPLETE",
        session_id: input.session_id,
        expected_observations: input.expected_observations,
        actual_observations: input.actual_observations,
        missing_observations: input.missing_observations,
        reconstructable_pnl: input.reconstructable_pnl,
        artifacts: input.artifacts,
        evidence_bundle_sha256: format!("{:x}", Sha256::digest(bundle)),
    };
    atomic_write(&cli.output, &serde_json::to_vec_pretty(&report)?)?;
    println!("PASS: complete simulation evidence chain verified");
    println!("OBSERVATIONS {}", report.actual_observations);
    println!("MISSING {}", report.missing_observations);
    Ok(())
}

fn validate(input: &EngineInput) -> Result<()> {
    if input.session_id.trim().is_empty()
        || input.expected_observations != input.actual_observations
        || input.missing_observations != 0
        || !input.reconstructable_pnl
    {
        bail!("simulation session is incomplete or P&L is not reconstructable")
    }
    let required = [
        "MARKET",
        "MOVERS",
        "PREDICTIONS",
        "OUTCOMES",
        "CANDIDATES",
        "EXECUTIONS",
        "POSITIONS",
        "LEDGER",
    ];
    let stages = input
        .artifacts
        .iter()
        .map(|artifact| artifact.stage.as_str())
        .collect::<BTreeSet<_>>();
    for stage in required {
        if !stages.contains(stage) {
            bail!("missing required full-simulation stage {stage}")
        }
    }
    for artifact in &input.artifacts {
        if artifact.sha256.len() != 64
            || !artifact.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            bail!("artifact {} has an invalid digest", artifact.stage)
        }
        let actual = tasty6_core::sha256_file(&artifact.path)?;
        if actual != artifact.sha256.to_ascii_lowercase() {
            bail!("artifact {} failed checksum verification", artifact.stage)
        }
    }
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("output path has no parent")?;
    fs::create_dir_all(parent)?;
    let partial = path.with_extension("partial");
    fs::write(&partial, bytes)?;
    fs::rename(partial, path)?;
    Ok(())
}
