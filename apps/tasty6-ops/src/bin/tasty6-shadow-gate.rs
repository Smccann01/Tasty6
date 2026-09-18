use anyhow::{Context, Result, bail};
use clap::Parser;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_core::{Capability, GateDisposition, OperatingMode, PermissionSet};
use tasty6_platform::{GateInput, ValidatedSetup, evaluate_gate};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-shadow-gate",
    about = "Fail-closed Build 13 live-selection shadow gate"
)]
struct Cli {
    input: PathBuf,
    #[arg(long)]
    output: PathBuf,
}

#[derive(Deserialize)]
struct Request {
    input: GateInput,
    active_setups: Vec<ValidatedSetup>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.output.exists() {
        bail!("refusing to overwrite gate decision")
    }
    let permissions = PermissionSet::baseline(OperatingMode::Shadow);
    permissions.validate()?;
    if permissions
        .capabilities
        .contains(&Capability::SubmitBrokerOrder)
    {
        bail!("shadow gate process unexpectedly has broker-write capability")
    }
    let request: Request = serde_json::from_slice(&fs::read(&cli.input)?)?;
    let decision = evaluate_gate(&request.input, &request.active_setups);
    atomic_write(&cli.output, &serde_json::to_vec_pretty(&decision)?)?;
    println!("PASS: shadow gate decision persisted");
    println!("DISPOSITION {:?}", decision.disposition);
    println!("BROKER_WRITE_CAPABILITY NONE");
    if decision.disposition == GateDisposition::Promoted {
        println!("PROMOTION IS SHADOW-ONLY; NO ORDER API EXISTS IN THIS PROCESS");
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
