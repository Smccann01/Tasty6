use anyhow::{Context, Result, bail};
use clap::Parser;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use tasty6_platform::{QualificationSample, qualify};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-qualify",
    about = "Build 12 performance and recovery qualification"
)]
struct Cli {
    samples_jsonl: PathBuf,
    #[arg(long)]
    output: PathBuf,
    #[arg(long)]
    concurrent_positions: u64,
    #[arg(long, default_value_t = 0)]
    unexplained_sequence_loss: u64,
    #[arg(long)]
    deterministic_recovery: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.output.exists() {
        bail!("refusing to overwrite qualification report")
    }
    let samples = BufReader::new(fs::File::open(&cli.samples_jsonl)?)
        .lines()
        .filter_map(|line| match line {
            Ok(value) if value.trim().is_empty() => None,
            other => Some(other),
        })
        .map(|line| -> Result<QualificationSample> { Ok(serde_json::from_str(&line?)?) })
        .collect::<Result<Vec<_>, _>>()?;
    if samples.is_empty() {
        bail!("qualification requires latency and capacity samples")
    }
    let report = qualify(
        &samples,
        cli.concurrent_positions,
        cli.unexplained_sequence_loss,
        cli.deterministic_recovery,
    );
    atomic_write(&cli.output, &serde_json::to_vec_pretty(&report)?)?;
    println!(
        "{}: Build 12 qualification",
        if report.passed { "PASS" } else { "FAIL" }
    );
    for failure in &report.failures {
        println!("FAILURE {failure}");
    }
    if !report.passed {
        bail!("qualification thresholds were not met")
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
