use crate::{ManifestError, SegmentManifest};
use chrono::{DateTime, Utc};
use std::path::PathBuf;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RetentionCandidate {
    pub manifest_path: PathBuf,
    pub segment_path: PathBuf,
    pub finalized_at: DateTime<Utc>,
    pub byte_count: u64,
}

/// Selects manifests older than a cutoff without deleting any data.
///
/// # Errors
///
/// Returns [`ManifestError`] if a manifest cannot be read.
pub fn retention_dry_run(
    manifest_paths: impl IntoIterator<Item = PathBuf>,
    cutoff: DateTime<Utc>,
) -> Result<Vec<RetentionCandidate>, ManifestError> {
    let mut candidates = Vec::new();
    for manifest_path in manifest_paths {
        let manifest = SegmentManifest::read(&manifest_path)?;
        if manifest.finalized_at < cutoff {
            candidates.push(RetentionCandidate {
                manifest_path,
                segment_path: manifest.segment_path,
                finalized_at: manifest.finalized_at,
                byte_count: manifest.byte_count,
            });
        }
    }
    candidates.sort_by_key(|candidate| candidate.finalized_at);
    Ok(candidates)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use tempfile::tempdir;

    #[test]
    fn dry_run_only_lists_old_manifests() {
        let directory = tempdir().unwrap();
        let old_path = directory.path().join("old.json");
        let new_path = directory.path().join("new.json");
        let old = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        let new = Utc.with_ymd_and_hms(2026, 9, 1, 0, 0, 0).unwrap();
        for (path, finalized_at) in [(&old_path, old), (&new_path, new)] {
            SegmentManifest {
                journal_version: 1,
                segment_path: path.with_extension("t6j"),
                record_count: 0,
                byte_count: 16,
                sha256: "00".repeat(32),
                finalized_at,
            }
            .write(path)
            .unwrap();
        }
        let cutoff = Utc.with_ymd_and_hms(2026, 6, 1, 0, 0, 0).unwrap();
        let candidates = retention_dry_run(vec![new_path, old_path.clone()], cutoff).unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].manifest_path, old_path);
    }
}
