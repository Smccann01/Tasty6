use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use clap::Parser;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT_MAX_ROOT_BYTES: u64 = 12 * 1024 * 1024 * 1024;
const DEFAULT_MINIMUM_FREE_BYTES: u64 = 20 * 1024 * 1024 * 1024;
const TRANSIENT_CURRENT_SESSION_PATHS: &[&str] = &[
    "raw.t6j",
    "normalized.t6j",
    "engine/runs",
    "engine/runtime-checkpoint.bin",
    "tastycast/forecasts.t6j",
    "tastycast/forecast-outcomes.t6j",
    "tastycast/model-forecasts.t6j",
    "tastycast/outcomes.t6j",
    "tastycast/latest",
    "wave/evaluations.jsonl",
    "wave/latest",
    "ui/views",
];

#[derive(Debug, Parser)]
#[command(
    name = "tasty6-storage-controller",
    about = "Plan or apply bounded deletion of verified transient market sessions"
)]
struct Arguments {
    #[arg(long, default_value = "data/live-read-only")]
    sessions_root: PathBuf,
    /// Exact basename of the currently completing session; it is never removed.
    #[arg(long)]
    current_session: String,
    /// Total newest session directories retained, including the current session.
    #[arg(long, default_value_t = 2)]
    keep_recent: usize,
    #[arg(long, default_value_t = DEFAULT_MAX_ROOT_BYTES)]
    max_root_bytes: u64,
    #[arg(long, default_value_t = DEFAULT_MINIMUM_FREE_BYTES)]
    minimum_free_bytes: u64,
    /// One-time migration escape hatch. Unverified sessions strictly older than this instant may
    /// be deleted only when they contain no `TastyCast` forecast journal. Normal operation omits it.
    #[arg(long)]
    dispose_uncompiled_before: Option<DateTime<Utc>>,
    #[arg(long, default_value_t = 5)]
    maximum_golden_sessions: usize,
    /// After a verified learning bundle exists, remove the exact transient journals and runtime
    /// caches from the completed current session. Golden sessions are never compacted.
    #[arg(long, default_value_t = false)]
    compact_current_after_learning: bool,
    /// Apply the verified plan. Without this flag the command is a dry run.
    #[arg(long, default_value_t = false)]
    apply: bool,
}

#[derive(Clone, Debug)]
struct SessionDirectory {
    name: String,
    path: PathBuf,
    started_at: DateTime<Utc>,
    bytes: u64,
    verified: bool,
    golden: bool,
    has_forecast_evidence: bool,
}

#[derive(Debug, Deserialize)]
struct LearningMarker {
    status: String,
    session: String,
}

#[derive(Debug, Serialize)]
struct RetentionReport {
    schema_version: u16,
    generated_at: DateTime<Utc>,
    mode: &'static str,
    root: String,
    current_session: String,
    root_bytes_before: u64,
    root_bytes_after: u64,
    maximum_root_bytes: u64,
    minimum_free_bytes: u64,
    deleted_bytes: u64,
    compacted_current_bytes: u64,
    compacted_current_paths: Vec<String>,
    deleted_sessions: Vec<String>,
    deleted_verified_learning: Vec<String>,
    deleted_uncompiled_transient: Vec<String>,
    retained_recent: Vec<String>,
    retained_golden: Vec<String>,
    blocked_unverified: Vec<String>,
    status: &'static str,
}

#[allow(clippy::too_many_lines)]
fn main() -> Result<()> {
    let arguments = Arguments::parse();
    validate_session_name(&arguments.current_session)?;
    if arguments.keep_recent == 0
        || arguments.max_root_bytes == 0
        || arguments.maximum_golden_sessions == 0
    {
        bail!("retention limits must be positive")
    }
    let root = arguments.sessions_root.canonicalize().with_context(|| {
        format!(
            "sessions root {} is unavailable",
            arguments.sessions_root.display()
        )
    })?;
    let mut sessions = discover_sessions(&root)?;
    if !sessions
        .iter()
        .any(|session| session.name == arguments.current_session)
    {
        bail!("current session is not an exact child of the sessions root")
    }
    let root_bytes_before = sessions.iter().map(|session| session.bytes).sum::<u64>();
    let (compacted_current_bytes, compacted_current_paths) =
        if arguments.compact_current_after_learning {
            let current = sessions
                .iter()
                .find(|session| session.name == arguments.current_session)
                .context("current session disappeared during retention planning")?;
            compact_verified_current(current, arguments.apply)?
        } else {
            (0, Vec::new())
        };
    if arguments.apply && compacted_current_bytes > 0 {
        sessions = discover_sessions(&root)?;
    } else if compacted_current_bytes > 0 {
        let current = sessions
            .iter_mut()
            .find(|session| session.name == arguments.current_session)
            .context("current session disappeared during retention planning")?;
        current.bytes = current.bytes.saturating_sub(compacted_current_bytes);
    }
    sessions.sort_by(|left, right| {
        right
            .started_at
            .cmp(&left.started_at)
            .then_with(|| right.name.cmp(&left.name))
    });
    let recent = sessions
        .iter()
        .take(arguments.keep_recent)
        .map(|session| session.name.clone())
        .collect::<Vec<_>>();
    let mut deletable = sessions
        .iter()
        .filter(|session| {
            session.name != arguments.current_session
                && !recent.contains(&session.name)
                && !session.golden
                && (session.verified
                    || arguments.dispose_uncompiled_before.is_some_and(|cutoff| {
                        !session.has_forecast_evidence
                            && session_timestamp(&session.name).is_ok_and(|time| time < cutoff)
                    }))
        })
        .collect::<Vec<_>>();
    deletable.sort_by(|left, right| {
        left.started_at
            .cmp(&right.started_at)
            .then_with(|| left.name.cmp(&right.name))
    });

    let mut deleted_bytes = 0_u64;
    let mut deleted_sessions = Vec::new();
    let mut deleted_verified_learning = Vec::new();
    let mut deleted_uncompiled_transient = Vec::new();
    for session in deletable {
        if arguments.apply {
            let canonical = session.path.canonicalize()?;
            if canonical.parent() != Some(root.as_path()) {
                bail!("refusing to remove a session outside the exact sessions root")
            }
            fs::remove_dir_all(&canonical).with_context(|| {
                format!("could not remove verified session {}", canonical.display())
            })?;
        }
        deleted_bytes = deleted_bytes.saturating_add(session.bytes);
        deleted_sessions.push(session.name.clone());
        if session.verified {
            deleted_verified_learning.push(session.name.clone());
        } else {
            deleted_uncompiled_transient.push(session.name.clone());
        }
    }
    let root_bytes_after = root_bytes_before
        .saturating_sub(compacted_current_bytes)
        .saturating_sub(deleted_bytes);
    let blocked_unverified = sessions
        .iter()
        .filter(|session| {
            session.name != arguments.current_session
                && !recent.contains(&session.name)
                && !session.golden
                && !session.verified
                && !arguments.dispose_uncompiled_before.is_some_and(|cutoff| {
                    !session.has_forecast_evidence
                        && session_timestamp(&session.name).is_ok_and(|time| time < cutoff)
                })
        })
        .map(|session| session.name.clone())
        .collect::<Vec<_>>();
    let retained_golden = sessions
        .iter()
        .filter(|session| session.golden)
        .map(|session| session.name.clone())
        .collect::<Vec<_>>();
    let status = if retained_golden.len() > arguments.maximum_golden_sessions {
        "OVER_GOLDEN_SESSION_LIMIT"
    } else if root_bytes_after <= arguments.max_root_bytes {
        "WITHIN_BUDGET"
    } else if blocked_unverified.is_empty() {
        "OVER_BUDGET_NO_ELIGIBLE_SESSIONS"
    } else {
        "OVER_BUDGET_BLOCKED_UNVERIFIED_SESSIONS"
    };
    let report = RetentionReport {
        schema_version: 1,
        generated_at: Utc::now(),
        mode: if arguments.apply { "APPLY" } else { "DRY_RUN" },
        root: root.display().to_string(),
        current_session: arguments.current_session,
        root_bytes_before,
        root_bytes_after,
        maximum_root_bytes: arguments.max_root_bytes,
        minimum_free_bytes: arguments.minimum_free_bytes,
        deleted_bytes,
        compacted_current_bytes,
        compacted_current_paths,
        deleted_sessions,
        deleted_verified_learning,
        deleted_uncompiled_transient,
        retained_recent: recent,
        retained_golden,
        blocked_unverified,
        status,
    };
    println!("{}", serde_json::to_string_pretty(&report)?);
    if report.status != "WITHIN_BUDGET" {
        bail!("session storage remains outside its fixed byte budget")
    }
    Ok(())
}

fn compact_verified_current(session: &SessionDirectory, apply: bool) -> Result<(u64, Vec<String>)> {
    if !session.verified {
        bail!("refusing to compact the current session before verified learning compilation")
    }
    if session.golden {
        bail!("refusing to compact an explicitly promoted golden session")
    }
    let canonical_session = session.path.canonicalize()?;
    let mut bytes = 0_u64;
    let mut paths = Vec::new();
    for relative in TRANSIENT_CURRENT_SESSION_PATHS {
        let path = session.path.join(relative);
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            bail!(
                "refusing to compact symlinked transient path {}",
                path.display()
            )
        }
        let path_bytes = if metadata.is_dir() {
            directory_bytes(&path)?
        } else if metadata.is_file() {
            metadata.len()
        } else {
            bail!(
                "refusing to compact unsupported transient path {}",
                path.display()
            )
        };
        if apply {
            let parent = path
                .parent()
                .context("transient path has no parent")?
                .canonicalize()?;
            if !parent.starts_with(&canonical_session) {
                bail!("refusing to compact a path outside the current session")
            }
            if metadata.is_dir() {
                fs::remove_dir_all(&path)?;
            } else {
                fs::remove_file(&path)?;
            }
        }
        bytes = bytes.saturating_add(path_bytes);
        paths.push((*relative).to_owned());
    }
    Ok((bytes, paths))
}

fn discover_sessions(root: &Path) -> Result<Vec<SessionDirectory>> {
    let mut sessions = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let metadata = fs::symlink_metadata(entry.path())?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            continue;
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("session name is not UTF-8"))?;
        validate_session_name(&name)?;
        let path = entry.path();
        let marker = verified_marker(&path, &name)?;
        let started_at = session_timestamp(&name)?;
        sessions.push(SessionDirectory {
            name,
            bytes: directory_bytes(&path)?,
            started_at,
            golden: path.join("golden-session.json").is_file(),
            has_forecast_evidence: path.join("tastycast/forecasts.t6j").is_file(),
            verified: marker,
            path,
        });
    }
    Ok(sessions)
}

fn verified_marker(path: &Path, session_name: &str) -> Result<bool> {
    let marker_path = path.join("learning-bundle-verified.json");
    if !marker_path.is_file() {
        return Ok(false);
    }
    let marker: LearningMarker = serde_json::from_slice(&fs::read(&marker_path)?)
        .with_context(|| format!("invalid learning marker {}", marker_path.display()))?;
    Ok(marker.status == "LEARNING_BUNDLE_VERIFIED" && marker.session == session_name)
}

fn directory_bytes(path: &Path) -> Result<u64> {
    let mut total = 0_u64;
    let mut pending = vec![path.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            let metadata = fs::symlink_metadata(entry.path())?;
            if metadata.file_type().is_symlink() {
                continue;
            }
            if metadata.is_dir() {
                pending.push(entry.path());
            } else if metadata.is_file() {
                total = total.saturating_add(metadata.len());
            }
        }
    }
    Ok(total)
}

fn validate_session_name(value: &str) -> Result<()> {
    if !value.starts_with("read-only-")
        || value.len() > 96
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        bail!("invalid bounded read-only session name")
    }
    Ok(())
}

fn session_timestamp(value: &str) -> Result<DateTime<Utc>> {
    let timestamp = value
        .strip_prefix("read-only-")
        .and_then(|value| value.get(..16))
        .context("session name has no bounded timestamp")?;
    Ok(chrono::NaiveDateTime::parse_from_str(timestamp, "%Y%m%dT%H%M%SZ")?.and_utc())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn only_exact_verified_children_are_deletion_eligible() {
        let root = tempdir().unwrap();
        let verified = root.path().join("read-only-20260917T131500Z-SPY");
        let unverified = root.path().join("read-only-20260918T131500Z-SPY");
        fs::create_dir_all(&verified).unwrap();
        fs::create_dir_all(&unverified).unwrap();
        fs::write(verified.join("payload"), b"evidence").unwrap();
        fs::write(
            verified.join("learning-bundle-verified.json"),
            br#"{"status":"LEARNING_BUNDLE_VERIFIED","session":"read-only-20260917T131500Z-SPY"}"#,
        )
        .unwrap();

        let sessions = discover_sessions(root.path()).unwrap();
        assert_eq!(sessions.len(), 2);
        assert!(
            sessions
                .iter()
                .find(|session| session.name.contains("20260917"))
                .unwrap()
                .verified
        );
        assert!(
            !sessions
                .iter()
                .find(|session| session.name.contains("20260918"))
                .unwrap()
                .verified
        );
    }

    #[test]
    fn invalid_or_traversing_session_names_are_rejected() {
        assert!(validate_session_name("../read-only-session").is_err());
        assert!(validate_session_name("session").is_err());
        assert!(validate_session_name("read-only-20260918T131500Z-SPY").is_ok());
    }

    #[test]
    fn verified_current_session_compaction_removes_only_transient_allowlist() {
        let root = tempdir().unwrap();
        let name = "read-only-20260918T131500Z-SPY";
        let session = root.path().join(name);
        fs::create_dir_all(session.join("engine/runs/run-1")).unwrap();
        fs::create_dir_all(session.join("tastycast")).unwrap();
        fs::write(session.join("raw.t6j"), b"raw").unwrap();
        fs::write(session.join("normalized.t6j"), b"normalized").unwrap();
        fs::write(session.join("engine/runs/run-1/events.t6j"), b"events").unwrap();
        fs::write(session.join("tastycast/forecasts.t6j"), b"forecast").unwrap();
        fs::write(session.join("session-storage-report.json"), b"keep").unwrap();
        fs::write(
            session.join("learning-bundle-verified.json"),
            format!(r#"{{"status":"LEARNING_BUNDLE_VERIFIED","session":"{name}"}}"#),
        )
        .unwrap();
        let discovered = discover_sessions(root.path()).unwrap();

        let (bytes, paths) = compact_verified_current(&discovered[0], true).unwrap();

        assert!(bytes > 0);
        assert!(paths.contains(&"raw.t6j".to_owned()));
        assert!(!session.join("raw.t6j").exists());
        assert!(!session.join("engine/runs").exists());
        assert!(session.join("session-storage-report.json").is_file());
        assert!(session.join("learning-bundle-verified.json").is_file());
    }
}
