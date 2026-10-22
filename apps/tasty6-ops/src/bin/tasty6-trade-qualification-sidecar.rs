use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use clap::{ArgAction, Parser};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tasty6_ops::projection_transport::{ProjectionSnapshot, read_snapshot_frame};
use tasty6_options::{
    TradeQualificationInput, TradeQualificationPolicy, TradeQualificationResult, qualify_trade,
};

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-trade-qualification-sidecar",
    about = "Independently reproduce shadow trade-qualification decisions from transient UI projections"
)]
struct Arguments {
    #[arg(long, default_value = "ui/public")]
    projection_root: PathBuf,
    #[arg(long)]
    state_dir: PathBuf,
    #[arg(long, default_value_t = 500)]
    poll_interval_ms: u64,
    /// Shared in-memory projection fan-out. When set, filesystem projection polling is disabled.
    #[arg(long)]
    snapshot_connect: Option<PathBuf>,
    /// Retain independently reproduced results. Disable for the RAM-only live path.
    #[arg(long, default_value_t = true, action = ArgAction::Set)]
    persist_results: bool,
    /// Zero runs until interrupted.
    #[arg(long, default_value_t = 0)]
    duration_seconds: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ShadowResultFile {
    schema_version: u16,
    symbol: String,
    source_decision_timestamp: Option<String>,
    generated_at: DateTime<Utc>,
    authority: &'static str,
    inline_mismatches: usize,
    results: Vec<TradeQualificationResult>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActiveViewManifest {
    schema_version: u16,
    views: Vec<ActiveViewEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActiveViewEntry {
    symbol: String,
    snapshot_id: String,
    decision_timestamp: DateTime<Utc>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let arguments = Arguments::parse();
    let latest_dir = arguments.state_dir.join("latest");
    if arguments.persist_results {
        fs::create_dir_all(&latest_dir)?;
    }
    if let Some(socket) = arguments.snapshot_connect.as_deref() {
        return run_memory_source(&arguments, &latest_dir, socket).await;
    }
    run_file_source(&arguments, &latest_dir).await
}

async fn run_file_source(arguments: &Arguments, latest_dir: &Path) -> Result<()> {
    let started = Instant::now();
    loop {
        if let Some(manifest) = load_active_manifest(&arguments.projection_root)? {
            let active_symbols = manifest
                .views
                .iter()
                .map(|entry| entry.symbol.clone())
                .collect::<BTreeSet<_>>();
            if arguments.persist_results {
                prune_inactive_results(latest_dir, &active_symbols)?;
            }
            for entry in &manifest.views {
                process_projection(
                    &arguments
                        .projection_root
                        .join("views")
                        .join(format!("{}.json", entry.symbol)),
                    arguments.persist_results.then_some(latest_dir),
                    entry,
                )?;
            }
        }
        if arguments.duration_seconds > 0
            && started.elapsed() >= Duration::from_secs(arguments.duration_seconds)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(arguments.poll_interval_ms.max(50))).await;
    }
    Ok(())
}

async fn run_memory_source(arguments: &Arguments, latest_dir: &Path, socket: &Path) -> Result<()> {
    let started = Instant::now();
    loop {
        if arguments.duration_seconds > 0
            && started.elapsed() >= Duration::from_secs(arguments.duration_seconds)
        {
            return Ok(());
        }
        let Ok(mut stream) = tokio::net::UnixStream::connect(socket).await else {
            tokio::time::sleep(Duration::from_millis(250)).await;
            continue;
        };
        loop {
            let snapshot = if arguments.duration_seconds == 0 {
                read_snapshot_frame(&mut stream).await?
            } else {
                let remaining = Duration::from_secs(arguments.duration_seconds)
                    .saturating_sub(started.elapsed());
                match tokio::time::timeout(remaining, read_snapshot_frame(&mut stream)).await {
                    Ok(result) => result?,
                    Err(_) => return Ok(()),
                }
            };
            let Some(snapshot) = snapshot else {
                break;
            };
            process_snapshot(arguments, latest_dir, &snapshot)?;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn process_snapshot(
    arguments: &Arguments,
    latest_dir: &Path,
    snapshot: &ProjectionSnapshot,
) -> Result<()> {
    let active_symbols = snapshot.views.keys().cloned().collect::<BTreeSet<_>>();
    if arguments.persist_results {
        prune_inactive_results(latest_dir, &active_symbols)?;
    }
    for (symbol, projection) in &snapshot.views {
        let snapshot_id = projection
            .get("snapshotId")
            .and_then(Value::as_str)
            .context("memory projection is missing snapshotId")?;
        let decision_timestamp = projection
            .get("decisionTimestamp")
            .and_then(Value::as_str)
            .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
            .map(|value| value.with_timezone(&Utc))
            .context("memory projection has an invalid decisionTimestamp")?;
        process_projection_value(
            projection,
            arguments.persist_results.then_some(latest_dir),
            &ActiveViewEntry {
                symbol: symbol.clone(),
                snapshot_id: snapshot_id.to_owned(),
                decision_timestamp,
            },
        )?;
    }
    Ok(())
}

fn load_active_manifest(root: &Path) -> Result<Option<ActiveViewManifest>> {
    let path = root.join("active-views.json");
    let Ok(bytes) = fs::read(&path) else {
        return Ok(None);
    };
    let manifest: ActiveViewManifest = serde_json::from_slice(&bytes)
        .with_context(|| format!("invalid active view manifest {}", path.display()))?;
    if manifest.schema_version != 1 {
        return Ok(None);
    }
    Ok(Some(manifest))
}

fn prune_inactive_results(latest_dir: &Path, active: &BTreeSet<String>) -> Result<()> {
    let Ok(entries) = fs::read_dir(latest_dir) else {
        return Ok(());
    };
    let active_files = active
        .iter()
        .map(|symbol| format!("{}.json", safe_symbol(symbol)))
        .collect::<BTreeSet<_>>();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        let is_json = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
        if path.is_file() && is_json && !active_files.contains(name) {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn process_projection(
    path: &Path,
    latest_dir: Option<&Path>,
    active: &ActiveViewEntry,
) -> Result<()> {
    let Ok(bytes) = fs::read(path) else {
        return Ok(());
    };
    let projection: Value = serde_json::from_slice(&bytes)
        .with_context(|| format!("invalid projection {}", path.display()))?;
    process_projection_value(&projection, latest_dir, active)
}

fn process_projection_value(
    projection: &Value,
    latest_dir: Option<&Path>,
    active: &ActiveViewEntry,
) -> Result<()> {
    let Some(symbol) = projection.get("symbol").and_then(Value::as_str) else {
        return Ok(());
    };
    let identity_matches = symbol == active.symbol
        && projection.get("snapshotId").and_then(Value::as_str) == Some(&active.snapshot_id)
        && projection
            .get("decisionTimestamp")
            .and_then(Value::as_str)
            .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
            .map(|value| value.with_timezone(&Utc))
            == Some(active.decision_timestamp);
    if !identity_matches {
        return Ok(());
    }
    let mut results = Vec::new();
    let mut mismatches = 0;
    for opportunity in projection
        .get("strategyOpportunities")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(request) = opportunity.get("tradeQualificationInput") else {
            continue;
        };
        let input: TradeQualificationInput = serde_json::from_value(request.clone())
            .context("invalid trade qualification request")?;
        let result = qualify_trade(&input, TradeQualificationPolicy::shadow_v1());
        if let Some(inline) = opportunity.get("tradeQualification") {
            let inline: TradeQualificationResult = serde_json::from_value(inline.clone())
                .context("invalid inline trade qualification result")?;
            if inline != result {
                mismatches += 1;
            }
        }
        results.push(result);
    }
    let output = ShadowResultFile {
        schema_version: 1,
        symbol: symbol.to_owned(),
        source_decision_timestamp: projection
            .get("decisionTimestamp")
            .and_then(Value::as_str)
            .map(str::to_owned),
        generated_at: Utc::now(),
        authority: "SHADOW_ONLY_UNVALIDATED",
        inline_mismatches: mismatches,
        results,
    };
    if let Some(latest_dir) = latest_dir {
        write_atomic(
            &latest_dir.join(format!("{}.json", safe_symbol(symbol))),
            &serde_json::to_vec_pretty(&output)?,
        )?;
    }
    Ok(())
}

fn safe_symbol(symbol: &str) -> String {
    symbol
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-') {
                character
            } else {
                '_'
            }
        })
        .collect()
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let partial = path.with_extension("json.partial");
    fs::write(&partial, bytes)?;
    fs::rename(partial, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn inactive_shadow_results_are_pruned_without_touching_active_symbols() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("AMD.json"), b"active").unwrap();
        fs::write(directory.path().join("OLD.json"), b"stale").unwrap();
        fs::write(directory.path().join("notes.txt"), b"unrelated").unwrap();

        prune_inactive_results(directory.path(), &BTreeSet::from(["AMD".to_owned()])).unwrap();

        assert!(directory.path().join("AMD.json").is_file());
        assert!(!directory.path().join("OLD.json").exists());
        assert!(directory.path().join("notes.txt").is_file());
    }

    #[test]
    fn mismatched_manifest_identity_never_publishes_shadow_output() {
        let directory = tempfile::tempdir().unwrap();
        let projection_path = directory.path().join("AMD.json");
        let latest = directory.path().join("latest");
        fs::create_dir(&latest).unwrap();
        let decision = Utc.with_ymd_and_hms(2026, 9, 18, 15, 0, 0).unwrap();
        fs::write(
            &projection_path,
            serde_json::to_vec(&serde_json::json!({
                "symbol":"AMD",
                "snapshotId":"old",
                "decisionTimestamp":decision,
                "strategyOpportunities":[]
            }))
            .unwrap(),
        )
        .unwrap();
        let active = ActiveViewEntry {
            symbol: "AMD".to_owned(),
            snapshot_id: "current".to_owned(),
            decision_timestamp: decision,
        };

        process_projection(&projection_path, Some(&latest), &active).unwrap();

        assert!(!latest.join("AMD.json").exists());
    }
}
