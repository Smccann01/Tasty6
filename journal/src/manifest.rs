use crate::{JournalError, JournalReader};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tasty6_core::sha256_file;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SegmentManifest {
    pub journal_version: u16,
    pub segment_path: PathBuf,
    pub record_count: usize,
    pub byte_count: u64,
    pub sha256: String,
    pub finalized_at: DateTime<Utc>,
}

impl SegmentManifest {
    /// Builds a manifest after fully verifying a segment.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError`] if the segment cannot be read or verified.
    pub fn build(
        path: impl AsRef<Path>,
        finalized_at: DateTime<Utc>,
    ) -> Result<Self, JournalError> {
        let path = path.as_ref();
        let record_count = verified_record_count(path)?;
        let byte_count = fs::metadata(path)?.len();
        Ok(Self {
            journal_version: 1,
            segment_path: path.to_owned(),
            record_count,
            byte_count,
            sha256: sha256_file(path)?,
            finalized_at,
        })
    }

    /// Verifies the segment against the manifest and re-scans every record.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError`] when the file differs from the manifest or journal validation
    /// fails.
    pub fn verify(&self, path: impl AsRef<Path>) -> Result<(), ManifestError> {
        let path = path.as_ref();
        let byte_count = fs::metadata(path)?.len();
        if byte_count != self.byte_count {
            return Err(ManifestError::SizeMismatch {
                expected: self.byte_count,
                actual: byte_count,
            });
        }
        let digest = sha256_file(path)?;
        if digest != self.sha256 {
            return Err(ManifestError::DigestMismatch);
        }
        let count = verified_record_count(path)?;
        if count != self.record_count {
            return Err(ManifestError::CountMismatch {
                expected: self.record_count,
                actual: count,
            });
        }
        Ok(())
    }

    /// Writes a human-readable manifest atomically via a temporary sibling file.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError`] for serialization or file-system failures.
    pub fn write(&self, path: impl AsRef<Path>) -> Result<(), ManifestError> {
        let path = path.as_ref();
        let temporary = path.with_extension("partial");
        fs::write(&temporary, serde_json::to_vec_pretty(self)?)?;
        fs::rename(temporary, path)?;
        Ok(())
    }

    /// Reads a manifest from disk.
    ///
    /// # Errors
    ///
    /// Returns [`ManifestError`] for file-system or serialization failures.
    pub fn read(path: impl AsRef<Path>) -> Result<Self, ManifestError> {
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
}

fn verified_record_count(path: &Path) -> Result<usize, JournalError> {
    let mut reader = JournalReader::open(path)?;
    let mut count = 0_usize;
    while reader.read_next()?.is_some() {
        count = count
            .checked_add(1)
            .ok_or(JournalError::LengthConversion(u64::MAX))?;
    }
    Ok(count)
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Journal(#[from] JournalError),
    #[error("segment size mismatch: expected={expected}, actual={actual}")]
    SizeMismatch { expected: u64, actual: u64 },
    #[error("segment SHA-256 digest does not match manifest")]
    DigestMismatch,
    #[error("segment record count mismatch: expected={expected}, actual={actual}")]
    CountMismatch { expected: usize, actual: usize },
    #[error("segment length cannot be represented as u64: {0} bytes")]
    FileLengthOverflow(usize),
}
