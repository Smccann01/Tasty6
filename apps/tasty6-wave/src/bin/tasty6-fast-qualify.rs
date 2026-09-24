use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use clap::Parser;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use tasty6_wave::{
    FastEntryOutcome, FastEntryQualificationPolicy, FrozenCampaign, issue_fast_wave_activation,
    qualify_fast_entry,
};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-fast-qualify",
    about = "Qualify the prebuilt Wave fast-entry path on chronological paired evidence"
)]
struct Cli {
    /// Immutable frozen campaign JSON.
    campaign: PathBuf,
    /// Chronological JSONL fast-entry outcomes.
    outcomes: PathBuf,
    /// New qualification report path. Existing files are never overwritten.
    output: PathBuf,
    /// Optionally issue a content-bound SIM-only activation when every gate passes.
    #[arg(long)]
    activation_output: Option<PathBuf>,
    /// Activation timestamp. Defaults to now and is always embedded in the content identity.
    #[arg(long)]
    activated_at: Option<DateTime<Utc>>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    refuse_existing(&cli.output)?;
    if let Some(path) = &cli.activation_output {
        refuse_existing(path)?;
    }
    let campaign: FrozenCampaign = serde_json::from_slice(
        &fs::read(&cli.campaign)
            .with_context(|| format!("read campaign {}", cli.campaign.display()))?,
    )?;
    let outcomes = read_outcomes(&cli.outcomes)?;
    let report = qualify_fast_entry(
        &campaign,
        &outcomes,
        FastEntryQualificationPolicy::default(),
    )?;
    write_new_json(&cli.output, &report)?;
    if let Some(path) = &cli.activation_output {
        let activation = issue_fast_wave_activation(
            &campaign,
            &report,
            cli.activated_at.unwrap_or_else(Utc::now),
        )?;
        write_new_json(path, &activation)?;
    }
    eprintln!("EVALUATED: {} fast-entry opportunities", outcomes.len());
    eprintln!("DISPOSITION: {:?}", report.disposition);
    Ok(())
}

fn read_outcomes(path: &std::path::Path) -> Result<Vec<FastEntryOutcome>> {
    let file = File::open(path).with_context(|| format!("open outcomes {}", path.display()))?;
    BufReader::new(file)
        .lines()
        .enumerate()
        .filter_map(|(index, line)| match line {
            Ok(line) if line.trim().is_empty() => None,
            result => Some((index, result)),
        })
        .map(|(index, line)| {
            serde_json::from_str(&line.with_context(|| format!("read line {}", index + 1))?)
                .with_context(|| format!("decode outcome line {}", index + 1))
        })
        .collect()
}

fn refuse_existing(path: &std::path::Path) -> Result<()> {
    if path.exists() {
        bail!("refusing to overwrite {}", path.display())
    }
    Ok(())
}

fn write_new_json(path: &std::path::Path, value: &impl serde::Serialize) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    serde_json::to_writer_pretty(&mut file, value)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    Ok(())
}
