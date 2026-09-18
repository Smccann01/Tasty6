use anyhow::{Context, Result, bail};
use clap::Parser;
use serde::Serialize;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use tasty6_platform::{TwinComparison, TwinRecord, compare_twin};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-twin-analyze",
    about = "Governed Build 15 live/simulation divergence analysis"
)]
struct Cli {
    input_jsonl: PathBuf,
    #[arg(long)]
    output: PathBuf,
}

#[derive(Serialize)]
struct Report {
    schema_version: u16,
    status: &'static str,
    source_sha256: String,
    records: u64,
    completed: u64,
    unresolved: u64,
    comparisons: Vec<TwinComparison>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.output.exists() {
        bail!("refusing to overwrite twin report")
    }
    let records = BufReader::new(fs::File::open(&cli.input_jsonl)?)
        .lines()
        .filter_map(|line| match line {
            Ok(value) if value.trim().is_empty() => None,
            other => Some(other),
        })
        .map(|line| -> Result<TwinRecord> { Ok(serde_json::from_str(&line?)?) })
        .collect::<Result<Vec<_>, _>>()?;
    let comparisons = records.iter().map(compare_twin).collect::<Vec<_>>();
    if comparisons
        .iter()
        .any(|row| !row.completed && (row.incident_id.is_none() || row.reason.is_none()))
    {
        bail!("every unresolved twin requires an incident ID and reason")
    }
    let completed =
        u64::try_from(comparisons.iter().filter(|row| row.completed).count()).unwrap_or(u64::MAX);
    let report = Report {
        schema_version: 1,
        status: "BUILD_15_TWIN_ACCOUNTING_COMPLETE",
        source_sha256: tasty6_core::sha256_file(&cli.input_jsonl)?,
        records: u64::try_from(records.len()).unwrap_or(u64::MAX),
        completed,
        unresolved: u64::try_from(records.len())
            .unwrap_or(u64::MAX)
            .saturating_sub(completed),
        comparisons,
    };
    atomic_write(&cli.output, &serde_json::to_vec_pretty(&report)?)?;
    println!("PASS: every live order is accounted for in twin analysis");
    println!("COMPLETED {}", report.completed);
    println!("UNRESOLVED {}", report.unresolved);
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
