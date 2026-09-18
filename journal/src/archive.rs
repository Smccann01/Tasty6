use crate::{ManifestError, SegmentManifest};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read};
use std::path::Path;

/// Compresses a verified segment with Zstandard and verifies decompression byte-for-byte.
///
/// # Errors
///
/// Returns [`ArchiveError`] if manifest verification, compression, or round-trip verification
/// fails.
pub fn archive_segment(
    source: impl AsRef<Path>,
    manifest: &SegmentManifest,
    archive: impl AsRef<Path>,
) -> Result<(), ArchiveError> {
    let source = source.as_ref();
    let archive = archive.as_ref();
    manifest.verify(source)?;
    let temporary = archive.with_extension("partial");
    let input = File::open(source)?;
    let output = File::create(&temporary)?;
    zstd::stream::copy_encode(BufReader::new(input), BufWriter::new(output), 6)?;

    let (decoded_bytes, decoded_sha256) = digest_decoded_archive(&temporary)?;
    if decoded_bytes != manifest.byte_count || decoded_sha256 != manifest.sha256 {
        return Err(ArchiveError::RoundTripMismatch);
    }
    fs::rename(temporary, archive)?;
    Ok(())
}

fn digest_decoded_archive(path: &Path) -> Result<(u64, String), std::io::Error> {
    let mut decoder = zstd::stream::read::Decoder::new(BufReader::new(File::open(path)?))?;
    let mut digest = Sha256::new();
    let mut total = 0_u64;
    let mut buffer = vec![0_u8; 64 * 1024].into_boxed_slice();
    loop {
        let count = decoder.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total = total.saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
        digest.update(&buffer[..count]);
    }
    Ok((total, hex::encode(digest.finalize())))
}

/// Restores a Zstandard archive and verifies the restored journal against its manifest.
///
/// # Errors
///
/// Returns [`ArchiveError`] if decompression, restoration, or manifest verification fails.
pub fn restore_segment(
    archive: impl AsRef<Path>,
    manifest: &SegmentManifest,
    destination: impl AsRef<Path>,
) -> Result<(), ArchiveError> {
    let destination = destination.as_ref();
    let temporary = destination.with_extension("partial");
    let input = File::open(archive)?;
    let output = File::create(&temporary)?;
    zstd::stream::copy_decode(BufReader::new(input), BufWriter::new(output))?;
    manifest.verify(&temporary)?;
    fs::rename(temporary, destination)?;
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error("archive decompression did not reproduce the source bytes")]
    RoundTripMismatch,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{JournalRecord, JournalWriter};
    use chrono::Utc;
    use tasty6_core::EventId;
    use tempfile::tempdir;

    #[test]
    fn archive_restore_is_identity_preserving() {
        let directory = tempdir().unwrap();
        let source = directory.path().join("segment.t6j");
        let archive = directory.path().join("segment.t6j.zst");
        let restored = directory.path().join("restored.t6j");
        let mut writer = JournalWriter::open(&source).unwrap();
        writer
            .append(&JournalRecord {
                record_id: EventId::derived("archive-test"),
                schema_version: 1,
                record_type: "TEST".to_owned(),
                payload: b"payload".to_vec(),
            })
            .unwrap();
        drop(writer);
        let manifest = SegmentManifest::build(&source, Utc::now()).unwrap();
        archive_segment(&source, &manifest, &archive).unwrap();
        restore_segment(&archive, &manifest, &restored).unwrap();
        assert_eq!(fs::read(source).unwrap(), fs::read(restored).unwrap());
    }
}
