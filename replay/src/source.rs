use journal::{JournalError, JournalReader};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tasty6_core::{EventEnvelope, EventId};
use tasty6_market::RawCapture;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RawReplayRecord {
    pub record_id: EventId,
    pub capture: RawCapture,
    pub occurrence: u32,
    /// Additional operational delivery delay. This never changes the captured receive time.
    pub delivery_delay_milliseconds: u64,
}

pub trait RawMarketSource {
    /// Reads the immutable raw records in journal order.
    ///
    /// # Errors
    ///
    /// Returns an error if the source is corrupt or contains the wrong record contract.
    fn records(&self) -> Result<Vec<RawReplayRecord>, ReplaySourceError>;
}

#[derive(Clone, Debug)]
pub struct JournalRawSource {
    path: PathBuf,
}

pub struct JournalRawStream {
    reader: JournalReader,
}

#[derive(Clone, Debug)]
pub struct JournalNormalizedSource {
    path: PathBuf,
}

pub struct JournalNormalizedStream {
    reader: JournalReader,
}

impl JournalNormalizedSource {
    #[must_use]
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_owned(),
        }
    }

    /// Opens a bounded-memory stream of already-normalized canonical events.
    ///
    /// # Errors
    ///
    /// Returns an error if the journal header is invalid.
    pub fn stream(&self) -> Result<JournalNormalizedStream, ReplaySourceError> {
        Ok(JournalNormalizedStream {
            reader: JournalReader::open_streaming(&self.path)?,
        })
    }
}

impl Iterator for JournalNormalizedStream {
    type Item = Result<EventEnvelope, ReplaySourceError>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.reader.read_next() {
            Ok(Some(record)) => Some(record.to_event().map_err(ReplaySourceError::from)),
            Ok(None) => None,
            Err(error) => Some(Err(error.into())),
        }
    }
}

impl JournalRawSource {
    #[must_use]
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_owned(),
        }
    }

    /// Opens a bounded-memory stream over verified raw records.
    ///
    /// # Errors
    ///
    /// Returns an error if the journal header is invalid.
    pub fn stream(&self) -> Result<JournalRawStream, ReplaySourceError> {
        Ok(JournalRawStream {
            reader: JournalReader::open_streaming(&self.path)?,
        })
    }
}

impl Iterator for JournalRawStream {
    type Item = Result<RawReplayRecord, ReplaySourceError>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.reader.read_next() {
            Ok(Some(record)) => Some(decode_record(record)),
            Ok(None) => None,
            Err(error) => Some(Err(error.into())),
        }
    }
}

fn decode_record(record: journal::JournalRecord) -> Result<RawReplayRecord, ReplaySourceError> {
    if record.record_type != "RAW_MARKET_CAPTURE" {
        return Err(ReplaySourceError::UnexpectedRecordType(record.record_type));
    }
    let capture = serde_json::from_slice(&record.payload)?;
    Ok(RawReplayRecord {
        record_id: record.record_id,
        capture,
        occurrence: 0,
        delivery_delay_milliseconds: 0,
    })
}

impl RawMarketSource for JournalRawSource {
    fn records(&self) -> Result<Vec<RawReplayRecord>, ReplaySourceError> {
        JournalReader::open(&self.path)?
            .read_all()?
            .into_iter()
            .map(decode_record)
            .collect()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ReplaySourceError {
    #[error(transparent)]
    Journal(#[from] JournalError),
    #[error("raw capture payload did not match its schema")]
    Json(#[from] serde_json::Error),
    #[error("raw replay source contained unexpected record type {0}")]
    UnexpectedRecordType(String),
}
