use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use clap::{Parser, Subcommand};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use tasty6_journal::{
    JournalReader, SegmentManifest, StorageDenominators, archive_segment,
    build_session_storage_report, restore_segment, retention_dry_run,
};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-journal",
    about = "Inspect and protect Tasty 6 journal segments"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    Verify {
        segment: PathBuf,
        #[arg(long)]
        manifest: Option<PathBuf>,
    },
    Dump {
        segment: PathBuf,
        /// Print each verified event envelope as JSON instead of the compact record index.
        #[arg(long)]
        payload: bool,
    },
    Finalize {
        segment: PathBuf,
        manifest: PathBuf,
    },
    Archive {
        segment: PathBuf,
        manifest: PathBuf,
        archive: PathBuf,
    },
    Restore {
        archive: PathBuf,
        manifest: PathBuf,
        destination: PathBuf,
    },
    RetentionDryRun {
        directory: PathBuf,
        #[arg(long)]
        before: DateTime<Utc>,
    },
    SessionReport {
        directory: PathBuf,
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(long)]
        event_count: Option<u64>,
        #[arg(long)]
        duration_minutes: Option<u64>,
        #[arg(long)]
        symbol_count: Option<u64>,
        #[arg(long)]
        option_contract_count: Option<u64>,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Verify { segment, manifest } => {
            let count = verified_count(&segment)?;
            if let Some(manifest) = manifest {
                SegmentManifest::read(manifest)?.verify(&segment)?;
            }
            println!("PASS: {count} records in {}", segment.display());
        }
        Command::Dump { segment, payload } => {
            let mut reader = JournalReader::open(segment)?;
            while let Some(record) = reader.read_next()? {
                if payload {
                    println!("{}", serde_json::to_string(&record.to_event()?)?);
                } else {
                    println!(
                        "{}\t{}\t{} bytes",
                        record.record_id,
                        record.record_type,
                        record.payload.len()
                    );
                }
            }
        }
        Command::Finalize { segment, manifest } => {
            let built = SegmentManifest::build(&segment, Utc::now())?;
            built.write(&manifest)?;
            println!("PASS: wrote {}", manifest.display());
        }
        Command::Archive {
            segment,
            manifest,
            archive,
        } => {
            let manifest = SegmentManifest::read(manifest)?;
            archive_segment(segment, &manifest, &archive)?;
            println!("PASS: wrote verified archive {}", archive.display());
        }
        Command::Restore {
            archive,
            manifest,
            destination,
        } => {
            let manifest = SegmentManifest::read(manifest)?;
            restore_segment(archive, &manifest, &destination)?;
            println!("PASS: restored and verified {}", destination.display());
        }
        Command::RetentionDryRun { directory, before } => {
            let manifests = fs::read_dir(&directory)
                .with_context(|| format!("read {}", directory.display()))?
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|value| value == "json"));
            let candidates = retention_dry_run(manifests, before)?;
            let bytes: u64 = candidates
                .iter()
                .map(|candidate| candidate.byte_count)
                .sum();
            for candidate in &candidates {
                println!(
                    "WOULD_DELETE\t{}\t{}\t{} bytes",
                    candidate.finalized_at,
                    candidate.segment_path.display(),
                    candidate.byte_count
                );
            }
            println!(
                "DRY_RUN_ONLY: {} segments, {} bytes",
                candidates.len(),
                bytes
            );
        }
        Command::SessionReport {
            directory,
            output,
            event_count,
            duration_minutes,
            symbol_count,
            option_contract_count,
        } => write_session_report(
            &directory,
            output.as_ref(),
            StorageDenominators {
                event_count,
                duration_minutes,
                symbol_count,
                option_contract_count,
            },
        )?,
    }
    Ok(())
}

fn write_session_report(
    directory: &std::path::Path,
    output: Option<&PathBuf>,
    denominators: StorageDenominators,
) -> Result<()> {
    let report = build_session_storage_report(directory, denominators)?;
    let encoded = serde_json::to_vec_pretty(&report)?;
    if let Some(output) = output {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output)
            .with_context(|| format!("refused to overwrite storage report {}", output.display()))?;
        file.write_all(&encoded)?;
        file.sync_all()?;
        println!("PASS: wrote {}", output.display());
    } else {
        println!(
            "{}",
            String::from_utf8(encoded).context("JSON was not UTF-8")?
        );
    }
    Ok(())
}

fn verified_count(path: &std::path::Path) -> Result<u64> {
    let mut reader = JournalReader::open(path)?;
    let mut count = 0_u64;
    while reader.read_next()?.is_some() {
        count = count.saturating_add(1);
    }
    Ok(count)
}
