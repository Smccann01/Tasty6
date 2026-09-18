use anyhow::{Context, Result, bail};
use clap::Parser;
use serde::Serialize;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use tasty6_platform::{ResearchObservation, research_metrics};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-research",
    about = "Regenerate Build 10 reports from frozen evidence"
)]
struct Cli {
    input_jsonl: PathBuf,
    #[arg(long)]
    output: PathBuf,
    #[arg(long)]
    experiment_name: String,
    #[arg(long)]
    code_version: String,
    #[arg(long)]
    config_hash: String,
    #[arg(long)]
    cost_model_version: String,
    #[arg(long)]
    fill_policy_version: String,
}

#[derive(Serialize)]
struct Report {
    schema_version: u16,
    status: &'static str,
    experiment_name: String,
    source_sha256: String,
    code_version: String,
    config_hash: String,
    cost_model_version: String,
    fill_policy_version: String,
    observations: u64,
    metrics: Vec<tasty6_platform::ResearchMetrics>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.output.exists() {
        bail!("refusing to overwrite research report")
    }
    require_hash(&cli.config_hash)?;
    let input = fs::File::open(&cli.input_jsonl)
        .with_context(|| format!("read {}", cli.input_jsonl.display()))?;
    let mut rows = Vec::new();
    for line in BufReader::new(input).lines() {
        let line = line?;
        if !line.trim().is_empty() {
            rows.push(serde_json::from_str::<ResearchObservation>(&line)?);
        }
    }
    let report = Report {
        schema_version: 1,
        status: "BUILD_10_RESEARCH_COMPLETE",
        experiment_name: cli.experiment_name,
        source_sha256: tasty6_core::sha256_file(&cli.input_jsonl)?,
        code_version: required(cli.code_version, "code version")?,
        config_hash: cli.config_hash,
        cost_model_version: required(cli.cost_model_version, "cost model version")?,
        fill_policy_version: required(cli.fill_policy_version, "fill policy version")?,
        observations: u64::try_from(rows.len()).unwrap_or(u64::MAX),
        metrics: research_metrics(&rows),
    };
    atomic_write(&cli.output, &serde_json::to_vec_pretty(&report)?)?;
    println!("PASS: reproducible Build 10 report written");
    println!("OBSERVATIONS {}", report.observations);
    println!("OUTPUT {}", cli.output.display());
    Ok(())
}

fn require_hash(value: &str) -> Result<()> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("config hash must be a 64-character hexadecimal digest")
    }
    Ok(())
}

fn required(value: String, name: &str) -> Result<String> {
    if value.trim().is_empty() {
        bail!("{name} cannot be empty")
    }
    Ok(value)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("output path has no parent")?;
    fs::create_dir_all(parent)?;
    let partial = path.with_extension("partial");
    fs::write(&partial, bytes)?;
    fs::rename(partial, path)?;
    Ok(())
}
