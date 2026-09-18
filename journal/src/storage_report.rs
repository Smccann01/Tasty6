//! Read-only storage qualification for one completed or in-progress session directory.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StorageCategory {
    Raw,
    Normalized,
    Snapshot,
    Mover,
    Prediction,
    Options,
    Simulation,
    Research,
    Ui,
    Reports,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RetentionClass {
    SourceEvidence,
    AuditEvidence,
    RebuildableProjection,
    Unclassified,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StorageBucket {
    pub category: StorageCategory,
    pub retention_class: RetentionClass,
    pub file_count: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StorageFile {
    pub relative_path: PathBuf,
    pub category: StorageCategory,
    pub retention_class: RetentionClass,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionStorageReport {
    pub session_directory: PathBuf,
    pub total_files: u64,
    pub total_bytes: u64,
    pub source_evidence_bytes: u64,
    pub audit_evidence_bytes: u64,
    pub rebuildable_projection_bytes: u64,
    pub unclassified_bytes: u64,
    pub bytes_per_event: Option<f64>,
    pub bytes_per_minute: Option<f64>,
    pub bytes_per_symbol: Option<f64>,
    pub bytes_per_option_contract: Option<f64>,
    pub buckets: Vec<StorageBucket>,
    pub files: Vec<StorageFile>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct StorageDenominators {
    pub event_count: Option<u64>,
    pub duration_minutes: Option<u64>,
    pub symbol_count: Option<u64>,
    pub option_contract_count: Option<u64>,
}

/// Scans regular files without following symbolic links and calculates a streaming SHA-256 for
/// every retained artifact.
///
/// # Errors
///
/// Fails if the directory cannot be read, a file changes/disappears during inspection, or any
/// artifact cannot be checksummed.
pub fn build_session_storage_report(
    session_directory: impl AsRef<Path>,
    denominators: StorageDenominators,
) -> Result<SessionStorageReport, StorageReportError> {
    let session_directory = session_directory.as_ref();
    if !session_directory.is_dir() {
        return Err(StorageReportError::NotDirectory);
    }
    let mut paths = Vec::new();
    collect_files(session_directory, session_directory, &mut paths)?;
    paths.sort();

    let mut files = Vec::with_capacity(paths.len());
    let mut grouped = BTreeMap::<(StorageCategory, RetentionClass), (u64, u64)>::new();
    for relative_path in paths {
        let absolute = session_directory.join(&relative_path);
        let bytes = absolute.metadata()?.len();
        let category = classify(&relative_path);
        let retention_class = retention_class(category);
        let entry = grouped.entry((category, retention_class)).or_default();
        entry.0 = entry.0.saturating_add(1);
        entry.1 = entry.1.saturating_add(bytes);
        files.push(StorageFile {
            relative_path,
            category,
            retention_class,
            bytes,
            sha256: sha256_file(&absolute)?,
        });
    }
    let buckets = grouped
        .into_iter()
        .map(
            |((category, retention_class), (file_count, bytes))| StorageBucket {
                category,
                retention_class,
                file_count,
                bytes,
            },
        )
        .collect::<Vec<_>>();
    let total_bytes = files.iter().map(|file| file.bytes).sum();
    let class_bytes = |class| {
        files
            .iter()
            .filter(|file| file.retention_class == class)
            .map(|file| file.bytes)
            .sum()
    };
    Ok(SessionStorageReport {
        session_directory: session_directory.to_path_buf(),
        total_files: files.len() as u64,
        total_bytes,
        source_evidence_bytes: class_bytes(RetentionClass::SourceEvidence),
        audit_evidence_bytes: class_bytes(RetentionClass::AuditEvidence),
        rebuildable_projection_bytes: class_bytes(RetentionClass::RebuildableProjection),
        unclassified_bytes: class_bytes(RetentionClass::Unclassified),
        bytes_per_event: ratio(total_bytes, denominators.event_count),
        bytes_per_minute: ratio(total_bytes, denominators.duration_minutes),
        bytes_per_symbol: ratio(total_bytes, denominators.symbol_count),
        bytes_per_option_contract: ratio(total_bytes, denominators.option_contract_count),
        buckets,
        files,
    })
}

fn collect_files(root: &Path, directory: &Path, output: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in directory.read_dir()? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            collect_files(root, &entry.path(), output)?;
        } else if file_type.is_file() {
            output.push(
                entry
                    .path()
                    .strip_prefix(root)
                    .map_err(io::Error::other)?
                    .to_path_buf(),
            );
        }
    }
    Ok(())
}

fn classify(path: &Path) -> StorageCategory {
    let text = path.to_string_lossy().to_ascii_lowercase();
    for (needle, category) in [
        ("raw", StorageCategory::Raw),
        ("normalized", StorageCategory::Normalized),
        ("snapshot", StorageCategory::Snapshot),
        ("mover", StorageCategory::Mover),
        ("tracking", StorageCategory::Mover),
        ("prediction", StorageCategory::Prediction),
        ("option", StorageCategory::Options),
        ("spread", StorageCategory::Options),
        ("simulation", StorageCategory::Simulation),
        ("position", StorageCategory::Simulation),
        ("research", StorageCategory::Research),
        ("candidate", StorageCategory::Research),
        ("ledger", StorageCategory::Research),
        ("replay-view", StorageCategory::Ui),
        ("ui", StorageCategory::Ui),
        ("report", StorageCategory::Reports),
        ("manifest", StorageCategory::Reports),
    ] {
        if text.contains(needle) {
            return category;
        }
    }
    StorageCategory::Other
}

const fn retention_class(category: StorageCategory) -> RetentionClass {
    match category {
        StorageCategory::Raw => RetentionClass::SourceEvidence,
        StorageCategory::Normalized
        | StorageCategory::Prediction
        | StorageCategory::Options
        | StorageCategory::Simulation
        | StorageCategory::Research => RetentionClass::AuditEvidence,
        StorageCategory::Snapshot
        | StorageCategory::Mover
        | StorageCategory::Ui
        | StorageCategory::Reports => RetentionClass::RebuildableProjection,
        StorageCategory::Other => RetentionClass::Unclassified,
    }
}

#[allow(clippy::cast_precision_loss)]
fn ratio(bytes: u64, denominator: Option<u64>) -> Option<f64> {
    denominator
        .filter(|value| *value > 0)
        .map(|value| bytes as f64 / value as f64)
}

fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0_u8; 1024 * 1024].into_boxed_slice();
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

#[derive(Debug, thiserror::Error)]
pub enum StorageReportError {
    #[error("session storage report target is not a directory")]
    NotDirectory,
    #[error("session storage report could not read an artifact")]
    Io(#[from] io::Error),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn report_is_recursive_classified_and_checksum_backed() {
        let directory = tempdir().unwrap();
        fs::create_dir(directory.path().join("ui")).unwrap();
        fs::write(directory.path().join("raw.t6j"), b"source").unwrap();
        fs::write(directory.path().join("predictions.jsonl"), b"evidence").unwrap();
        fs::write(directory.path().join("ui/replay-view.json"), b"projection").unwrap();
        let report = build_session_storage_report(
            directory.path(),
            StorageDenominators {
                event_count: Some(2),
                duration_minutes: Some(1),
                symbol_count: Some(1),
                option_contract_count: Some(2),
            },
        )
        .unwrap();
        assert_eq!(report.total_files, 3);
        assert_eq!(report.source_evidence_bytes, 6);
        assert_eq!(report.audit_evidence_bytes, 8);
        assert_eq!(report.rebuildable_projection_bytes, 10);
        assert_eq!(report.bytes_per_event, Some(12.0));
        assert!(report.files.iter().all(|file| file.sha256.len() == 64));
    }

    #[cfg(unix)]
    #[test]
    fn report_does_not_follow_symbolic_links() {
        use std::os::unix::fs::symlink;
        let directory = tempdir().unwrap();
        let outside = tempdir().unwrap();
        fs::write(outside.path().join("secret"), b"not-session-data").unwrap();
        symlink(outside.path().join("secret"), directory.path().join("link")).unwrap();
        let report =
            build_session_storage_report(directory.path(), StorageDenominators::default()).unwrap();
        assert_eq!(report.total_files, 0);
    }
}
