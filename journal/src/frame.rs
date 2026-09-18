use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use tasty6_core::{EventEnvelope, EventId};

const MAGIC: &[u8; 8] = b"T6JNL001";
const JOURNAL_VERSION: u16 = 1;
const HEADER_SIZE: usize = 16;
const HEADER_SIZE_U64: u64 = 16;
const DIGEST_SIZE: usize = 32;
const MAX_BODY_SIZE: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct JournalRecord {
    pub record_id: EventId,
    pub schema_version: u16,
    pub record_type: String,
    #[serde(with = "base64_bytes")]
    pub payload: Vec<u8>,
}

impl JournalRecord {
    /// Encodes a validated event envelope as a journal record.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError`] when the envelope is invalid or cannot be encoded.
    pub fn from_event(event: &EventEnvelope) -> Result<Self, JournalError> {
        event.validate().map_err(JournalError::InvalidEvent)?;
        Ok(Self {
            record_id: event.event_id,
            schema_version: event.schema_version,
            record_type: event.event_type.clone(),
            payload: serde_json::to_vec(event)?,
        })
    }

    /// Decodes this record as an event envelope.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError`] when the record payload is not a valid, matching event envelope.
    pub fn to_event(&self) -> Result<EventEnvelope, JournalError> {
        let event: EventEnvelope = serde_json::from_slice(&self.payload)?;
        event.validate().map_err(JournalError::InvalidEvent)?;
        if event.event_id != self.record_id
            || event.schema_version != self.schema_version
            || event.event_type != self.record_type
        {
            return Err(JournalError::EnvelopeMismatch(self.record_id));
        }
        Ok(event)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppendOutcome {
    Written { offset: u64 },
    Duplicate,
}

pub struct JournalWriter {
    path: PathBuf,
    writer: BufWriter<File>,
    known_ids: Option<HashSet<EventId>>,
}

impl JournalWriter {
    /// Opens a valid segment for append or creates a new segment.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError`] for I/O, corruption, truncation, or unsupported format versions.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, JournalError> {
        Self::open_internal(path.as_ref(), true)
    }

    /// Opens an append-only segment without retaining every historical record ID in memory.
    ///
    /// The producer must generate unique IDs. Duplicates within one append batch are still
    /// rejected, and final [`crate::SegmentManifest`] construction performs the exact segment-wide
    /// duplicate audit. This mode is intended for high-volume, single-owner output streams.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError`] for I/O, corruption, truncation, or unsupported format versions.
    pub fn open_append_only(path: impl AsRef<Path>) -> Result<Self, JournalError> {
        Self::open_internal(path.as_ref(), false)
    }

    fn open_internal(path: &Path, index_ids: bool) -> Result<Self, JournalError> {
        let path = path.to_owned();
        let exists = path.exists();
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;

        if !exists || file.metadata()?.len() == 0 {
            write_header(&mut file)?;
            file.sync_data()?;
        }

        let mut reader = JournalReader::open_streaming(&path)?;
        let mut known_ids = index_ids.then(HashSet::new);
        while let Some(record) = reader.read_next()? {
            if known_ids
                .as_mut()
                .is_some_and(|ids| !ids.insert(record.record_id))
            {
                return Err(JournalError::DuplicateRecord(record.record_id));
            }
        }
        file.seek(SeekFrom::End(0))?;
        Ok(Self {
            path,
            writer: BufWriter::new(file),
            known_ids,
        })
    }

    /// Appends and durably flushes a record unless its ID already exists.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError`] if the record is invalid, too large, or cannot be persisted.
    pub fn append(&mut self, record: &JournalRecord) -> Result<AppendOutcome, JournalError> {
        Ok(self.append_batch(std::slice::from_ref(record))?[0])
    }

    /// Appends a group of records with one durable flush while preserving record boundaries.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError`] before writing if any new record is invalid or too large, or if
    /// the batch cannot be persisted.
    pub fn append_batch(
        &mut self,
        records: &[JournalRecord],
    ) -> Result<Vec<AppendOutcome>, JournalError> {
        let mut pending_ids = HashSet::new();
        let mut encoded = Vec::with_capacity(records.len());
        for record in records {
            validate_record(record)?;
            if self
                .known_ids
                .as_ref()
                .is_some_and(|ids| ids.contains(&record.record_id))
                || !pending_ids.insert(record.record_id)
            {
                encoded.push(None);
            } else {
                let body = encode_body(record)?;
                validate_encoded_body_size(body.len())?;
                encoded.push(Some(body));
            }
        }

        let mut outcomes = Vec::with_capacity(records.len());
        for (record, body) in records.iter().zip(encoded) {
            let Some(body) = body else {
                outcomes.push(AppendOutcome::Duplicate);
                continue;
            };
            let body_len =
                u32::try_from(body.len()).map_err(|_| JournalError::RecordTooLarge(body.len()))?;
            let offset = self.writer.stream_position()?;
            self.writer.write_all(&body_len.to_le_bytes())?;
            self.writer.write_all(&body)?;
            self.writer.write_all(&Sha256::digest(&body))?;
            if let Some(known_ids) = &mut self.known_ids {
                known_ids.insert(record.record_id);
            }
            outcomes.push(AppendOutcome::Written { offset });
        }
        if outcomes
            .iter()
            .any(|outcome| matches!(outcome, AppendOutcome::Written { .. }))
        {
            self.writer.flush()?;
            self.writer.get_ref().sync_data()?;
        }
        Ok(outcomes)
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

mod base64_bytes {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        STANDARD.encode(bytes).serialize(serializer)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Vec<u8>, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum EncodedBytes {
            Base64(String),
            Legacy(Vec<u8>),
        }

        match EncodedBytes::deserialize(deserializer)? {
            EncodedBytes::Base64(encoded) => {
                STANDARD.decode(encoded).map_err(serde::de::Error::custom)
            }
            EncodedBytes::Legacy(bytes) => Ok(bytes),
        }
    }
}

pub struct JournalReader {
    reader: BufReader<File>,
    seen_ids: Option<HashSet<EventId>>,
}

impl JournalReader {
    /// Opens and validates a journal segment header.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError`] for I/O, invalid magic, truncation, or unsupported versions.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, JournalError> {
        let file = File::open(path)?;
        let mut reader = BufReader::new(file);
        read_header(&mut reader)?;
        Ok(Self {
            reader,
            seen_ids: Some(HashSet::new()),
        })
    }

    /// Opens a checksum-validating streaming reader without retaining every prior record ID.
    /// Use this for already-qualified immutable inputs when bounded memory is more important than
    /// repeating the segment-wide duplicate-ID audit performed during qualification.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError`] for I/O, invalid magic, truncation, or unsupported versions.
    pub fn open_streaming(path: impl AsRef<Path>) -> Result<Self, JournalError> {
        let file = File::open(path)?;
        let mut reader = BufReader::new(file);
        read_header(&mut reader)?;
        Ok(Self {
            reader,
            seen_ids: None,
        })
    }

    /// Returns the byte offset of the next unread frame.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the underlying stream position cannot be read.
    pub fn stream_position(&mut self) -> Result<u64, JournalError> {
        Ok(self.reader.stream_position()?)
    }

    /// Seeks a streaming reader to a previously checkpointed frame boundary.
    ///
    /// The caller must bind the offset to a checksummed runtime checkpoint and the same append-only
    /// source segment. The reader rejects offsets before the journal header or beyond the current
    /// file length. The next normal read still validates the complete frame checksum.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid offset or underlying I/O failure.
    pub fn seek_to_checkpoint(&mut self, offset: u64) -> Result<(), JournalError> {
        let file_len = self.reader.get_ref().metadata()?.len();
        if offset < HEADER_SIZE_U64 || offset > file_len {
            return Err(JournalError::InvalidCheckpointOffset { offset, file_len });
        }
        self.reader.seek(SeekFrom::Start(offset))?;
        if let Some(seen) = &mut self.seen_ids {
            seen.clear();
        }
        Ok(())
    }

    /// Reads and verifies the next record, or returns `None` at a clean end of segment.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError`] for truncation, checksum failure, duplicate IDs, or invalid data.
    pub fn read_next(&mut self) -> Result<Option<JournalRecord>, JournalError> {
        let offset = self.reader.stream_position()?;
        let Some(body_len) = read_optional_u32(&mut self.reader)? else {
            return Ok(None);
        };
        let body_len = usize::try_from(body_len)
            .map_err(|_| JournalError::LengthConversion(u64::from(body_len)))?;
        if body_len > MAX_BODY_SIZE {
            return Err(JournalError::RecordTooLarge(body_len));
        }
        let mut body = vec![0_u8; body_len];
        read_exact_at(&mut self.reader, &mut body, offset)?;
        let mut expected_digest = [0_u8; DIGEST_SIZE];
        read_exact_at(&mut self.reader, &mut expected_digest, offset)?;
        let actual_digest = Sha256::digest(&body);
        if actual_digest.as_slice() != expected_digest {
            return Err(JournalError::ChecksumMismatch { offset });
        }
        let record = decode_body(&body)?;
        validate_record(&record)?;
        if self
            .seen_ids
            .as_mut()
            .is_some_and(|seen_ids| !seen_ids.insert(record.record_id))
        {
            return Err(JournalError::DuplicateRecord(record.record_id));
        }
        Ok(Some(record))
    }

    /// Reads the next complete record from a journal that may still be growing. An incomplete tail
    /// is left unread and reported as `None`; every complete frame still receives normal schema,
    /// checksum, and duplicate validation.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError`] for a complete but corrupt/invalid frame or I/O failure.
    pub fn read_next_available(&mut self) -> Result<Option<JournalRecord>, JournalError> {
        let offset = self.reader.stream_position()?;
        let file_len = self.reader.get_ref().metadata()?.len();
        let available = file_len.saturating_sub(offset);
        if available < 4 {
            return Ok(None);
        }
        let mut length_bytes = [0_u8; 4];
        self.reader.read_exact(&mut length_bytes)?;
        let body_len_u32 = u32::from_le_bytes(length_bytes);
        let body_len = usize::try_from(body_len_u32)
            .map_err(|_| JournalError::LengthConversion(u64::from(body_len_u32)))?;
        if body_len > MAX_BODY_SIZE {
            return Err(JournalError::RecordTooLarge(body_len));
        }
        let frame_size = 4_u64
            .checked_add(u64::from(body_len_u32))
            .and_then(|value| value.checked_add(u64::try_from(DIGEST_SIZE).ok()?))
            .ok_or(JournalError::LengthConversion(u64::from(body_len_u32)))?;
        if available < frame_size {
            self.reader.seek(SeekFrom::Start(offset))?;
            return Ok(None);
        }
        let mut body = vec![0_u8; body_len];
        self.reader.read_exact(&mut body)?;
        let mut expected_digest = [0_u8; DIGEST_SIZE];
        self.reader.read_exact(&mut expected_digest)?;
        let actual_digest = Sha256::digest(&body);
        if actual_digest.as_slice() != expected_digest {
            return Err(JournalError::ChecksumMismatch { offset });
        }
        let record = decode_body(&body)?;
        validate_record(&record)?;
        if self
            .seen_ids
            .as_mut()
            .is_some_and(|seen_ids| !seen_ids.insert(record.record_id))
        {
            return Err(JournalError::DuplicateRecord(record.record_id));
        }
        Ok(Some(record))
    }

    /// Reads and verifies every record in this segment.
    ///
    /// # Errors
    ///
    /// Returns [`JournalError`] for truncation, checksum failure, duplicate IDs, or invalid data.
    pub fn read_all(mut self) -> Result<Vec<JournalRecord>, JournalError> {
        let mut records = Vec::new();
        while let Some(record) = self.read_next()? {
            records.push(record);
        }
        Ok(records)
    }
}

fn write_header(file: &mut File) -> Result<(), JournalError> {
    file.write_all(MAGIC)?;
    file.write_all(&JOURNAL_VERSION.to_le_bytes())?;
    file.write_all(&[0_u8; 6])?;
    Ok(())
}

fn read_header(reader: &mut BufReader<File>) -> Result<(), JournalError> {
    let mut header = [0_u8; HEADER_SIZE];
    reader
        .read_exact(&mut header)
        .map_err(|error| match error.kind() {
            io::ErrorKind::UnexpectedEof => JournalError::TruncatedHeader,
            _ => JournalError::Io(error),
        })?;
    if &header[..8] != MAGIC {
        return Err(JournalError::InvalidMagic);
    }
    let version = u16::from_le_bytes([header[8], header[9]]);
    if version != JOURNAL_VERSION {
        return Err(JournalError::UnsupportedJournalVersion(version));
    }
    Ok(())
}

fn encode_body(record: &JournalRecord) -> Result<Vec<u8>, JournalError> {
    Ok(serde_json::to_vec(record)?)
}

fn decode_body(body: &[u8]) -> Result<JournalRecord, JournalError> {
    Ok(serde_json::from_slice(body)?)
}

fn validate_record(record: &JournalRecord) -> Result<(), JournalError> {
    if record.schema_version != 1 {
        return Err(JournalError::UnsupportedRecordSchema(record.schema_version));
    }
    if record.record_type.trim().is_empty() {
        return Err(JournalError::EmptyRecordType);
    }
    if record.payload.len() > MAX_BODY_SIZE {
        return Err(JournalError::RecordTooLarge(record.payload.len()));
    }
    Ok(())
}

fn validate_encoded_body_size(body_size: usize) -> Result<(), JournalError> {
    if body_size > MAX_BODY_SIZE {
        Err(JournalError::RecordTooLarge(body_size))
    } else {
        Ok(())
    }
}

fn read_optional_u32(reader: &mut BufReader<File>) -> Result<Option<u32>, JournalError> {
    let mut bytes = [0_u8; 4];
    match reader.read(&mut bytes)? {
        0 => Ok(None),
        4 => Ok(Some(u32::from_le_bytes(bytes))),
        count => {
            reader
                .read_exact(&mut bytes[count..])
                .map_err(|_| JournalError::TruncatedRecord {
                    offset: reader.stream_position().unwrap_or(HEADER_SIZE_U64),
                })?;
            Ok(Some(u32::from_le_bytes(bytes)))
        }
    }
}

fn read_exact_at(
    reader: &mut BufReader<File>,
    buffer: &mut [u8],
    offset: u64,
) -> Result<(), JournalError> {
    reader
        .read_exact(buffer)
        .map_err(|error| match error.kind() {
            io::ErrorKind::UnexpectedEof => JournalError::TruncatedRecord { offset },
            _ => JournalError::Io(error),
        })
}

#[derive(Debug, thiserror::Error)]
pub enum JournalError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("journal header is truncated")]
    TruncatedHeader,
    #[error("journal magic is invalid")]
    InvalidMagic,
    #[error("unsupported journal version {0}")]
    UnsupportedJournalVersion(u16),
    #[error("unsupported record schema {0}")]
    UnsupportedRecordSchema(u16),
    #[error("record type cannot be empty")]
    EmptyRecordType,
    #[error("record at offset {offset} is truncated")]
    TruncatedRecord { offset: u64 },
    #[error("record at offset {offset} failed its checksum")]
    ChecksumMismatch { offset: u64 },
    #[error("checkpoint offset {offset} is outside journal bounds (file length {file_len})")]
    InvalidCheckpointOffset { offset: u64, file_len: u64 },
    #[error("record is too large: {0} bytes")]
    RecordTooLarge(usize),
    #[error("record length {0} cannot be represented on this platform")]
    LengthConversion(u64),
    #[error("duplicate record ID {0}")]
    DuplicateRecord(EventId),
    #[error("journal record and event envelope metadata do not match for {0}")]
    EnvelopeMismatch(EventId),
    #[error("event envelope is invalid: {0}")]
    InvalidEvent(#[source] tasty6_core::EventValidationError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, Write};
    use tempfile::tempdir;

    fn record(key: &str) -> JournalRecord {
        JournalRecord {
            record_id: EventId::derived(key),
            schema_version: 1,
            record_type: "TEST".to_owned(),
            payload: key.as_bytes().to_vec(),
        }
    }

    #[test]
    fn append_reopen_and_duplicate_are_exactly_once() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("segment.t6j");
        let first = record("one");
        {
            let mut writer = JournalWriter::open(&path).unwrap();
            assert!(matches!(
                writer.append(&first).unwrap(),
                AppendOutcome::Written { .. }
            ));
            assert_eq!(writer.append(&first).unwrap(), AppendOutcome::Duplicate);
        }
        let records = JournalReader::open(&path).unwrap().read_all().unwrap();
        assert_eq!(records, vec![first]);
        let writer = JournalWriter::open(&path).unwrap();
        assert_eq!(writer.known_ids.as_ref().unwrap().len(), 1);
    }

    #[test]
    fn append_only_writer_is_bounded_and_final_audit_detects_duplicates() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("append-only.t6j");
        let duplicate = record("duplicate-across-appends");
        let mut writer = JournalWriter::open_append_only(&path).unwrap();
        assert!(writer.known_ids.is_none());
        assert!(matches!(
            writer.append(&duplicate).unwrap(),
            AppendOutcome::Written { .. }
        ));
        assert!(matches!(
            writer.append(&duplicate).unwrap(),
            AppendOutcome::Written { .. }
        ));
        drop(writer);
        assert!(matches!(
            JournalReader::open(&path).unwrap().read_all(),
            Err(JournalError::DuplicateRecord(id)) if id == duplicate.record_id
        ));
    }

    #[test]
    fn batch_append_preserves_order_and_suppresses_duplicates() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("batch.t6j");
        let first = record("batch-one");
        let second = record("batch-two");
        let mut writer = JournalWriter::open(&path).unwrap();
        let outcomes = writer
            .append_batch(&[first.clone(), first.clone(), second.clone()])
            .unwrap();
        assert!(matches!(outcomes[0], AppendOutcome::Written { .. }));
        assert_eq!(outcomes[1], AppendOutcome::Duplicate);
        assert!(matches!(outcomes[2], AppendOutcome::Written { .. }));
        drop(writer);
        assert_eq!(
            JournalReader::open(path).unwrap().read_all().unwrap(),
            vec![first, second]
        );
    }

    #[test]
    fn truncated_record_fails_loudly() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("segment.t6j");
        let mut writer = JournalWriter::open(&path).unwrap();
        writer.append(&record("one")).unwrap();
        drop(writer);
        let mut file = OpenOptions::new().write(true).open(&path).unwrap();
        let length = file.metadata().unwrap().len();
        file.set_len(length - 3).unwrap();
        file.seek(SeekFrom::End(0)).unwrap();
        file.flush().unwrap();
        assert!(matches!(
            JournalReader::open(&path).unwrap().read_all(),
            Err(JournalError::TruncatedRecord { .. })
        ));
    }

    #[test]
    fn checksum_corruption_fails_loudly() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("segment.t6j");
        let mut writer = JournalWriter::open(&path).unwrap();
        writer.append(&record("one")).unwrap();
        drop(writer);
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        file.seek(SeekFrom::Start(HEADER_SIZE_U64 + 8)).unwrap();
        file.write_all(&[0xff]).unwrap();
        file.flush().unwrap();
        assert!(matches!(
            JournalReader::open(&path).unwrap().read_all(),
            Err(JournalError::ChecksumMismatch { .. } | JournalError::Json(_))
        ));
    }

    #[test]
    fn unknown_record_schema_fails() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("segment.t6j");
        let mut writer = JournalWriter::open(&path).unwrap();
        let mut unsupported = record("new-schema");
        unsupported.schema_version = 999;
        assert!(matches!(
            writer.append(&unsupported),
            Err(JournalError::UnsupportedRecordSchema(999))
        ));
    }

    #[test]
    fn encoded_frame_limit_is_checked_after_serialization() {
        assert!(validate_encoded_body_size(MAX_BODY_SIZE).is_ok());
        assert!(matches!(
            validate_encoded_body_size(MAX_BODY_SIZE + 1),
            Err(JournalError::RecordTooLarge(_))
        ));
    }

    #[test]
    fn growing_reader_observes_records_appended_after_clean_eof() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("growing.t6j");
        let mut writer = JournalWriter::open(&path).unwrap();
        let mut reader = JournalReader::open(&path).unwrap();
        assert!(reader.read_next_available().unwrap().is_none());
        let expected = record("late-record");
        writer.append(&expected).unwrap();
        assert_eq!(reader.read_next_available().unwrap(), Some(expected));
        assert!(reader.read_next_available().unwrap().is_none());
    }

    #[test]
    fn streaming_reader_resumes_at_a_checkpointed_frame_boundary() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("checkpoint.t6j");
        let mut writer = JournalWriter::open(&path).unwrap();
        let first = record("checkpoint-first");
        let second = record("checkpoint-second");
        writer.append(&first).unwrap();
        writer.append(&second).unwrap();
        drop(writer);

        let mut reader = JournalReader::open_streaming(&path).unwrap();
        assert_eq!(reader.read_next_available().unwrap(), Some(first));
        let offset = reader.stream_position().unwrap();
        assert_eq!(reader.read_next_available().unwrap(), Some(second.clone()));
        reader.seek_to_checkpoint(offset).unwrap();
        assert_eq!(reader.read_next_available().unwrap(), Some(second));
        assert!(matches!(
            reader.seek_to_checkpoint(1),
            Err(JournalError::InvalidCheckpointOffset { .. })
        ));
    }

    #[test]
    fn growing_reader_waits_at_an_incomplete_tail() {
        let directory = tempdir().unwrap();
        let path = directory.path().join("partial-tail.t6j");
        let writer = JournalWriter::open(&path).unwrap();
        drop(writer);
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(&[8_u8, 0_u8]).unwrap();
        file.flush().unwrap();
        let mut reader = JournalReader::open(&path).unwrap();
        assert!(reader.read_next_available().unwrap().is_none());
    }
}
