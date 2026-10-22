use anyhow::{Context, Result, bail};
use clap::Parser;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_variance::{
    VarianceQualificationObservation, VarianceQualificationPolicy, qualify_variance_population,
};

#[derive(Debug, Parser)]
#[command(name = "tasty6-volatility-qualify")]
#[command(about = "Evaluate a frozen volatility campaign without granting execution authority")]
struct Arguments {
    input: PathBuf,
    #[arg(long)]
    output: PathBuf,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QualificationInput {
    schema_version: u16,
    policy: VarianceQualificationPolicy,
    observations: Vec<VarianceQualificationObservation>,
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    if arguments.output.exists() {
        bail!("refusing to overwrite volatility qualification output")
    }
    let input: QualificationInput = serde_json::from_slice(
        &fs::read(&arguments.input)
            .with_context(|| format!("cannot read {}", arguments.input.display()))?,
    )
    .context("volatility qualification input is invalid")?;
    if input.schema_version != 1 {
        bail!("unsupported volatility qualification schema")
    }
    let report = qualify_variance_population(&input.observations, &input.policy)?;
    atomic_write(&arguments.output, &serde_json::to_vec_pretty(&report)?)?;
    println!(
        "volatility qualification: {:?} | observations={} days={} | {}",
        report.disposition,
        report.observation_count,
        report.independent_day_count,
        arguments.output.display()
    );
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, bytes)?;
    fs::rename(temporary, path)?;
    Ok(())
}
