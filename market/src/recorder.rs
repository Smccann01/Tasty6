use crate::{NormalizedMarketEvent, OptionSubscriptionDelta, normalize_dxlink_payload};
use chrono::{DateTime, Utc};
use journal::{AppendOutcome, JournalError, JournalReader, JournalRecord, JournalWriter};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::path::Path;
use tasty6_core::{
    CURRENT_SCHEMA_VERSION, ConfigHash, EventEnvelope, EventId, MarketOrigin, Origin, SessionId,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RawCapture {
    pub transport_sequence: u64,
    pub received_at: DateTime<Utc>,
    pub source: String,
    pub content_type: String,
    #[serde(with = "base64_bytes")]
    pub bytes: Vec<u8>,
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

#[derive(Clone, Debug)]
pub struct CapturedRaw {
    pub record_id: EventId,
    pub capture: RawCapture,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntegrityMetrics {
    /// Provider payloads accepted at the recorder boundary, whether retained or discarded.
    pub ingress_payloads: u64,
    /// Application payload bytes accepted before parsing; excludes TLS and transport framing.
    pub ingress_payload_bytes: u64,
    pub ingress_payloads_by_source: BTreeMap<String, u64>,
    pub ingress_payload_bytes_by_source: BTreeMap<String, u64>,
    pub raw_records: u64,
    pub normalized_events: u64,
    /// High-rate discovery ticks intentionally coalesced before entering the RAM journal.
    pub sampled_events_discarded: u64,
    pub duplicate_record_ids: u64,
    /// Exact repetitions observed within the bounded recent-payload window.
    pub exact_payload_repetitions: u64,
    pub malformed_payloads: u64,
    pub crossed_quotes: u64,
    pub receive_timestamp_regressions: u64,
    pub stale_intervals: u64,
    pub disconnects: u64,
    pub reconnects: u64,
    pub local_sequence_gaps: u64,
    pub provider_sequence_available: bool,
    pub provider_timestamp_available: bool,
    pub last_event_at: Option<DateTime<Utc>>,
}

pub struct MarketRecorder {
    raw: Option<JournalWriter>,
    raw_path: std::path::PathBuf,
    normalized: JournalWriter,
    session_id: SessionId,
    config_hash: ConfigHash,
    code_version: String,
    next_transport_sequence: u64,
    next_producer_sequence: u64,
    raw_digests: HashSet<[u8; 32]>,
    raw_digest_order: VecDeque<[u8; 32]>,
    last_raw_received_at: Option<DateTime<Utc>>,
    underlying_sample_interval_ms: u64,
    full_rate_underlyings: BTreeSet<String>,
    last_sampled_underlying_event_at: BTreeMap<(String, String), DateTime<Utc>>,
    metrics: IntegrityMetrics,
}

impl MarketRecorder {
    /// Opens restart-safe raw and normalized journals.
    ///
    /// # Errors
    ///
    /// Returns an error when either journal cannot be verified and opened.
    pub fn open(
        raw_path: impl AsRef<Path>,
        normalized_path: impl AsRef<Path>,
        session_id: SessionId,
        config_hash: ConfigHash,
        code_version: impl Into<String>,
    ) -> Result<Self, RecorderError> {
        let raw_path = raw_path.as_ref().to_owned();
        let normalized_path = normalized_path.as_ref().to_owned();
        let next_transport_sequence = next_raw_sequence(&raw_path)?;
        let next_producer_sequence = next_event_sequence(&normalized_path)?;
        let existing_raw = existing_raw_state(&raw_path)?;
        Ok(Self {
            raw: Some(JournalWriter::open_append_only(&raw_path)?),
            raw_path,
            normalized: JournalWriter::open_append_only(normalized_path)?,
            session_id,
            config_hash,
            code_version: code_version.into(),
            next_transport_sequence,
            next_producer_sequence,
            raw_digests: existing_raw.digests,
            raw_digest_order: existing_raw.digest_order,
            last_raw_received_at: existing_raw.last_received_at,
            underlying_sample_interval_ms: 0,
            full_rate_underlyings: BTreeSet::new(),
            last_sampled_underlying_event_at: BTreeMap::new(),
            metrics: IntegrityMetrics::default(),
        })
    }

    /// Opens a normalized event stream without retaining raw provider payloads.
    ///
    /// The raw payload remains in memory only long enough to normalize the frame. This mode is
    /// intended for bounded live operation where the market stream is an input, not a recording.
    ///
    /// # Errors
    ///
    /// Returns an error when the normalized journal cannot be verified and opened.
    pub fn open_normalized_only(
        raw_path: impl AsRef<Path>,
        normalized_path: impl AsRef<Path>,
        session_id: SessionId,
        config_hash: ConfigHash,
        code_version: impl Into<String>,
    ) -> Result<Self, RecorderError> {
        let raw_path = raw_path.as_ref().to_owned();
        let normalized_path = normalized_path.as_ref().to_owned();
        let next_producer_sequence = next_event_sequence(&normalized_path)?;
        Ok(Self {
            raw: None,
            raw_path,
            normalized: JournalWriter::open_append_only(normalized_path)?,
            session_id,
            config_hash,
            code_version: code_version.into(),
            next_transport_sequence: 1,
            next_producer_sequence,
            raw_digests: HashSet::new(),
            raw_digest_order: VecDeque::new(),
            last_raw_received_at: None,
            underlying_sample_interval_ms: 0,
            full_rate_underlyings: BTreeSet::new(),
            last_sampled_underlying_event_at: BTreeMap::new(),
            metrics: IntegrityMetrics::default(),
        })
    }

    /// Coalesces quote/trade updates for discovery-only underlyings before they enter the RAM
    /// journal. Active option roots stay full-rate because they can participate in SIM decisions.
    pub fn configure_underlying_sampling<I, S>(&mut self, interval_ms: u64, full_rate_roots: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.underlying_sample_interval_ms = interval_ms;
        self.full_rate_underlyings = full_rate_roots
            .into_iter()
            .map(|symbol| symbol.as_ref().to_ascii_uppercase())
            .collect();
        self.last_sampled_underlying_event_at.clear();
    }

    /// Durably stores one exact inbound payload inside its capture envelope.
    /// This must be called before any parsing or normalization.
    ///
    /// # Errors
    ///
    /// Returns an error if serialization or durable append fails.
    pub fn capture_raw(
        &mut self,
        source: impl Into<String>,
        content_type: impl Into<String>,
        received_at: DateTime<Utc>,
        bytes: Vec<u8>,
    ) -> Result<CapturedRaw, RecorderError> {
        let source = source.into();
        let content_type = content_type.into();
        let payload_bytes = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        self.metrics.ingress_payloads = self.metrics.ingress_payloads.saturating_add(1);
        self.metrics.ingress_payload_bytes = self
            .metrics
            .ingress_payload_bytes
            .saturating_add(payload_bytes);
        let source_payloads = self
            .metrics
            .ingress_payloads_by_source
            .entry(source.clone())
            .or_default();
        *source_payloads = source_payloads.saturating_add(1);
        let source_bytes = self
            .metrics
            .ingress_payload_bytes_by_source
            .entry(source.clone())
            .or_default();
        *source_bytes = source_bytes.saturating_add(payload_bytes);
        if self
            .last_raw_received_at
            .is_some_and(|previous| received_at < previous)
        {
            self.metrics.receive_timestamp_regressions += 1;
        }
        self.last_raw_received_at = Some(received_at);
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        if !observe_recent_digest(&mut self.raw_digests, &mut self.raw_digest_order, digest) {
            self.metrics.exact_payload_repetitions += 1;
        }
        let capture = RawCapture {
            transport_sequence: self.next_transport_sequence,
            received_at,
            source,
            content_type,
            bytes,
        };
        let record_id = EventId::new();
        if let Some(raw) = &mut self.raw {
            let record = JournalRecord {
                record_id,
                schema_version: CURRENT_SCHEMA_VERSION,
                record_type: "RAW_MARKET_CAPTURE".to_owned(),
                payload: serde_json::to_vec(&capture)?,
            };
            match raw.append(&record)? {
                AppendOutcome::Written { .. } => self.metrics.raw_records += 1,
                AppendOutcome::Duplicate => self.metrics.duplicate_record_ids += 1,
            }
        }
        self.next_transport_sequence += 1;
        self.metrics.last_event_at = Some(received_at);
        Ok(CapturedRaw { record_id, capture })
    }

    /// Normalizes a previously durable `DXLink` frame and journals every derived event.
    ///
    /// # Errors
    ///
    /// Returns an error when normalization or canonical journaling fails.
    pub fn normalize_dxlink(&mut self, raw: &CapturedRaw) -> Result<usize, RecorderError> {
        self.normalize_dxlink_events(raw).map(|events| events.len())
    }

    /// Normalizes, durably journals, and returns the exact canonical events created from a raw
    /// `DXLink` frame. Returning events only after the append succeeds lets live bounded consumers
    /// (mover discovery, projections) observe the same sequence that replay will later read.
    ///
    /// # Errors
    ///
    /// Returns an error when normalization or canonical journaling fails.
    pub fn normalize_dxlink_events(
        &mut self,
        raw: &CapturedRaw,
    ) -> Result<Vec<EventEnvelope>, RecorderError> {
        let events = match normalize_dxlink_payload(&raw.capture.bytes, raw.capture.received_at) {
            Ok(events) => events,
            Err(error) => {
                self.metrics.malformed_payloads += 1;
                return Err(RecorderError::Normalize(error));
            }
        };
        let mut records = Vec::with_capacity(events.len());
        for event in &events {
            if !self.retain_normalized_event(event) {
                self.metrics.sampled_events_discarded =
                    self.metrics.sampled_events_discarded.saturating_add(1);
                continue;
            }
            let envelope = self.normalized_envelope(raw, event)?;
            records.push(JournalRecord::from_event(&envelope)?);
        }
        let count = records.len();
        for outcome in self.normalized.append_batch(&records)? {
            match outcome {
                AppendOutcome::Written { .. } => self.metrics.normalized_events += 1,
                AppendOutcome::Duplicate => self.metrics.duplicate_record_ids += 1,
            }
            self.next_producer_sequence += 1;
        }
        debug_assert_eq!(count, records.len());
        records
            .into_iter()
            .map(|record| record.to_event().map_err(RecorderError::Journal))
            .collect()
    }

    /// Emits a canonical stream-health transition without placing secret material in payloads.
    ///
    /// # Errors
    ///
    /// Returns an error when the event cannot be journaled.
    pub fn record_health(
        &mut self,
        state: &str,
        reason: &str,
        at: DateTime<Utc>,
    ) -> Result<(), RecorderError> {
        if state == "DISCONNECTED" {
            self.metrics.disconnects += 1;
        } else if state == "RECONNECTED" {
            self.metrics.reconnects += 1;
        }
        let event_id = EventId::new();
        let envelope = EventEnvelope {
            event_id,
            event_type: "MARKET_STREAM_HEALTH".to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: self.session_id,
            causation_id: None,
            correlation_id: event_id,
            origin: Origin::Market(MarketOrigin {
                source_id: "tastytrade-dxlink".to_owned(),
                channel_id: "control".to_owned(),
                source_sequence: None,
                source_timestamp: at,
                receive_timestamp: at,
            }),
            decision_timestamp: at,
            config_hash: self.config_hash.clone(),
            code_version: self.code_version.clone(),
            payload: serde_json::json!({"state": state, "reason": reason}),
        };
        self.append_envelope(&envelope)
    }

    /// Journals an applied option-subscription transition. The transition contains only public
    /// symbols and bounded lifecycle metadata; broker credentials never enter this event.
    ///
    /// # Errors
    ///
    /// Returns an error when the transition cannot be serialized or durably journaled.
    pub fn record_subscription_delta(
        &mut self,
        delta: &OptionSubscriptionDelta,
        at: DateTime<Utc>,
    ) -> Result<(), RecorderError> {
        let underlying = delta.underlying_symbol.to_ascii_uppercase();
        if delta.add.is_empty() && !delta.remove.is_empty() {
            self.full_rate_underlyings.remove(&underlying);
        } else if !delta.add.is_empty() {
            self.full_rate_underlyings.insert(underlying);
        }
        let event_id = EventId::new();
        let envelope = EventEnvelope {
            event_id,
            event_type: "OPTION_SUBSCRIPTION_CHANGED".to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: self.session_id,
            causation_id: None,
            correlation_id: event_id,
            origin: Origin::Market(MarketOrigin {
                source_id: "tasty6-recorder".to_owned(),
                channel_id: "subscription-control".to_owned(),
                source_sequence: Some(delta.generation.to_string()),
                source_timestamp: at,
                receive_timestamp: at,
            }),
            decision_timestamp: at,
            config_hash: self.config_hash.clone(),
            code_version: self.code_version.clone(),
            payload: serde_json::to_value(delta)?,
        };
        self.append_envelope(&envelope)
    }

    /// Journals canonical reference or snapshot data after its corresponding raw capture.
    ///
    /// # Errors
    ///
    /// Returns an error when the event cannot be serialized or journaled.
    pub fn record_reference(
        &mut self,
        raw: &CapturedRaw,
        event_type: &str,
        payload: serde_json::Value,
    ) -> Result<(), RecorderError> {
        let event_id = EventId::new();
        let envelope = EventEnvelope {
            event_id,
            event_type: event_type.to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: self.session_id,
            causation_id: Some(raw.record_id),
            correlation_id: raw.record_id,
            origin: Origin::Market(MarketOrigin {
                source_id: "tastytrade-rest".to_owned(),
                channel_id: raw.capture.source.clone(),
                source_sequence: None,
                source_timestamp: raw.capture.received_at,
                receive_timestamp: raw.capture.received_at,
            }),
            decision_timestamp: raw.capture.received_at,
            config_hash: self.config_hash.clone(),
            code_version: self.code_version.clone(),
            payload,
        };
        self.append_envelope(&envelope)
    }

    /// Records one transition into a stale-input interval.
    ///
    /// # Errors
    ///
    /// Returns an error when the health event cannot be journaled.
    pub fn record_stale_interval(&mut self, at: DateTime<Utc>) -> Result<(), RecorderError> {
        self.metrics.stale_intervals += 1;
        self.record_health("STALE", "no-market-data-within-threshold", at)
    }

    /// Persists the cumulative integrity counters for the current recorder process.
    ///
    /// # Errors
    ///
    /// Returns an error when the summary event cannot be serialized or journaled.
    pub fn record_integrity_summary(&mut self, at: DateTime<Utc>) -> Result<(), RecorderError> {
        let event_id = EventId::new();
        let mut reported = self.metrics.clone();
        reported.normalized_events = reported.normalized_events.saturating_add(1);
        let envelope = EventEnvelope {
            event_id,
            event_type: "MARKET_INTEGRITY_SUMMARY".to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: self.session_id,
            causation_id: None,
            correlation_id: event_id,
            origin: Origin::Market(MarketOrigin {
                source_id: "tasty6-recorder".to_owned(),
                channel_id: "integrity".to_owned(),
                source_sequence: None,
                source_timestamp: at,
                receive_timestamp: at,
            }),
            decision_timestamp: at,
            config_hash: self.config_hash.clone(),
            code_version: self.code_version.clone(),
            payload: serde_json::to_value(reported)?,
        };
        self.append_envelope(&envelope)
    }

    #[must_use]
    pub const fn metrics(&self) -> &IntegrityMetrics {
        &self.metrics
    }

    #[must_use]
    pub fn raw_path(&self) -> &Path {
        &self.raw_path
    }

    #[must_use]
    pub fn normalized_path(&self) -> &Path {
        self.normalized.path()
    }

    fn normalized_envelope(
        &mut self,
        raw: &CapturedRaw,
        event: &NormalizedMarketEvent,
    ) -> Result<EventEnvelope, RecorderError> {
        if event.event_type == "Quote"
            && crossed_market(event.fields.get("bidPrice"), event.fields.get("askPrice"))
        {
            self.metrics.crossed_quotes += 1;
        }
        let event_id = EventId::new();
        Ok(EventEnvelope {
            event_id,
            event_type: format!("MARKET_{}", event.event_type.to_ascii_uppercase()),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: self.session_id,
            causation_id: Some(raw.record_id),
            correlation_id: raw.record_id,
            origin: Origin::Market(MarketOrigin {
                source_id: "tastytrade-dxlink".to_owned(),
                channel_id: "3".to_owned(),
                source_sequence: None,
                source_timestamp: event.source_timestamp,
                receive_timestamp: event.received_at,
            }),
            decision_timestamp: event.received_at,
            config_hash: self.config_hash.clone(),
            code_version: self.code_version.clone(),
            payload: serde_json::to_value(event)?,
        })
    }

    fn retain_normalized_event(&mut self, event: &NormalizedMarketEvent) -> bool {
        if self.underlying_sample_interval_ms == 0
            || event.symbol.starts_with('.')
            || self
                .full_rate_underlyings
                .contains(&event.symbol.to_ascii_uppercase())
            || !matches!(event.event_type.as_str(), "Quote" | "Trade")
        {
            return true;
        }
        let key = (event.symbol.to_ascii_uppercase(), event.event_type.clone());
        let retain = self
            .last_sampled_underlying_event_at
            .get(&key)
            .is_none_or(|prior| {
                event
                    .received_at
                    .signed_duration_since(*prior)
                    .num_milliseconds()
                    >= i64::try_from(self.underlying_sample_interval_ms).unwrap_or(i64::MAX)
            });
        if retain {
            self.last_sampled_underlying_event_at
                .insert(key, event.received_at);
        }
        retain
    }

    fn append_envelope(&mut self, event: &EventEnvelope) -> Result<(), RecorderError> {
        let record = JournalRecord::from_event(event)?;
        match self.normalized.append(&record)? {
            AppendOutcome::Written { .. } => self.metrics.normalized_events += 1,
            AppendOutcome::Duplicate => self.metrics.duplicate_record_ids += 1,
        }
        self.next_producer_sequence += 1;
        self.metrics.last_event_at = Some(event.decision_timestamp);
        Ok(())
    }
}

fn next_raw_sequence(path: &Path) -> Result<u64, RecorderError> {
    if !path.exists() || path.metadata()?.len() == 0 {
        return Ok(1);
    }
    let mut reader = JournalReader::open_streaming(path)?;
    let mut maximum = 0_u64;
    while let Some(record) = reader.read_next()? {
        if let Ok(capture) = serde_json::from_slice::<RawCapture>(&record.payload) {
            maximum = maximum.max(capture.transport_sequence);
        }
    }
    Ok(maximum.saturating_add(1))
}

fn next_event_sequence(path: &Path) -> Result<u64, RecorderError> {
    if !path.exists() || path.metadata()?.len() == 0 {
        return Ok(1);
    }
    let mut reader = JournalReader::open_streaming(path)?;
    let mut count = 0_u64;
    while reader.read_next()?.is_some() {
        count = count.saturating_add(1);
    }
    Ok(count.saturating_add(1))
}

struct ExistingRawState {
    digests: HashSet<[u8; 32]>,
    digest_order: VecDeque<[u8; 32]>,
    last_received_at: Option<DateTime<Utc>>,
}

fn existing_raw_state(path: &Path) -> Result<ExistingRawState, RecorderError> {
    if !path.exists() || path.metadata()?.len() == 0 {
        return Ok(ExistingRawState {
            digests: HashSet::new(),
            digest_order: VecDeque::new(),
            last_received_at: None,
        });
    }
    let mut digests = HashSet::new();
    let mut digest_order = VecDeque::new();
    let mut last_received_at = None;
    let mut reader = JournalReader::open_streaming(path)?;
    while let Some(record) = reader.read_next()? {
        if let Ok(capture) = serde_json::from_slice::<RawCapture>(&record.payload) {
            observe_recent_digest(
                &mut digests,
                &mut digest_order,
                Sha256::digest(&capture.bytes).into(),
            );
            last_received_at = Some(last_received_at.map_or(capture.received_at, |previous| {
                std::cmp::max(previous, capture.received_at)
            }));
        }
    }
    Ok(ExistingRawState {
        digests,
        digest_order,
        last_received_at,
    })
}

const RECENT_PAYLOAD_DIGEST_LIMIT: usize = 4_096;

fn observe_recent_digest(
    digests: &mut HashSet<[u8; 32]>,
    order: &mut VecDeque<[u8; 32]>,
    digest: [u8; 32],
) -> bool {
    if digests.contains(&digest) {
        return false;
    }
    digests.insert(digest);
    order.push_back(digest);
    if order.len() > RECENT_PAYLOAD_DIGEST_LIMIT
        && let Some(expired) = order.pop_front()
    {
        digests.remove(&expired);
    }
    true
}

fn crossed_market(bid: Option<&serde_json::Value>, ask: Option<&serde_json::Value>) -> bool {
    let number = |value: &serde_json::Value| {
        value
            .as_f64()
            .or_else(|| value.as_str().and_then(|text| text.parse::<f64>().ok()))
    };
    bid.and_then(number)
        .zip(ask.and_then(number))
        .is_some_and(|(bid, ask)| bid > ask && ask > 0.0)
}

#[derive(Debug, thiserror::Error)]
pub enum RecorderError {
    #[error(transparent)]
    Journal(#[from] JournalError),
    #[error("capture metadata could not be serialized")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Normalize(#[from] crate::DxlinkParseError),
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasty6_core::{OperatingMode, SystemConfig, hash_config};
    use tempfile::tempdir;

    fn recorder(directory: &Path) -> MarketRecorder {
        MarketRecorder::open(
            directory.join("raw.t6j"),
            directory.join("normalized.t6j"),
            SessionId::derived("recorder-test"),
            hash_config(&SystemConfig::baseline(OperatingMode::Research)).unwrap(),
            "test",
        )
        .unwrap()
    }

    #[test]
    fn raw_is_durable_even_when_normalization_fails() {
        let directory = tempdir().unwrap();
        let mut recorder = recorder(directory.path());
        let exact = b"not-json".to_vec();
        let raw = recorder
            .capture_raw("dxlink", "application/json", Utc::now(), exact.clone())
            .unwrap();
        assert!(recorder.normalize_dxlink(&raw).is_err());
        drop(recorder);
        let records = journal::JournalReader::open(directory.path().join("raw.t6j"))
            .unwrap()
            .read_all()
            .unwrap();
        let decoded: RawCapture = serde_json::from_slice(&records[0].payload).unwrap();
        assert_eq!(decoded.bytes, exact);
    }

    #[test]
    fn raw_precedes_normalized_and_lineage_points_back() {
        let directory = tempdir().unwrap();
        let mut recorder = recorder(directory.path());
        let raw = recorder
            .capture_raw(
                "dxlink",
                "application/json",
                Utc::now(),
                br#"{"type":"FEED_DATA","channel":3,"data":["Trade",["Trade","SPY",650.0,1000,10]]}"#.to_vec(),
            )
            .unwrap();
        assert_eq!(recorder.normalize_dxlink(&raw).unwrap(), 1);
        drop(recorder);
        let records = journal::JournalReader::open(directory.path().join("normalized.t6j"))
            .unwrap()
            .read_all()
            .unwrap();
        let event = records[0].to_event().unwrap();
        assert_eq!(event.causation_id, Some(raw.record_id));
    }

    #[test]
    fn normalized_only_mode_discards_raw_payload_after_normalization() {
        let directory = tempdir().unwrap();
        let raw_path = directory.path().join("raw.t6j");
        let normalized_path = directory.path().join("normalized.t6j");
        let mut recorder = MarketRecorder::open_normalized_only(
            &raw_path,
            &normalized_path,
            SessionId::derived("ram-first-recorder-test"),
            hash_config(&SystemConfig::baseline(OperatingMode::Research)).unwrap(),
            "test",
        )
        .unwrap();
        let raw = recorder
            .capture_raw(
                "dxlink",
                "application/json",
                Utc::now(),
                br#"{"type":"FEED_DATA","channel":3,"data":["Trade",["Trade","SPY",650.0,1000,10]]}"#
                    .to_vec(),
            )
            .unwrap();
        assert_eq!(recorder.normalize_dxlink(&raw).unwrap(), 1);
        assert_eq!(recorder.metrics().ingress_payloads, 1);
        assert_eq!(recorder.metrics().ingress_payload_bytes, 79);
        assert_eq!(recorder.metrics().ingress_payloads_by_source["dxlink"], 1);
        assert_eq!(
            recorder.metrics().ingress_payload_bytes_by_source["dxlink"],
            79
        );
        assert_eq!(recorder.metrics().raw_records, 0);
        assert!(!raw_path.exists());
        drop(recorder);
        assert_eq!(
            JournalReader::open(normalized_path)
                .unwrap()
                .read_all()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn discovery_ticks_are_sampled_while_active_roots_remain_full_rate() {
        let directory = tempdir().unwrap();
        let mut recorder = recorder(directory.path());
        recorder.configure_underlying_sampling(5_000, ["SPY"]);
        let started = Utc::now();
        let payload = |symbol: &str| {
            format!(
                r#"{{"type":"FEED_DATA","channel":3,"data":["Trade",["Trade","{symbol}",650.0,1000,10]]}}"#
            )
            .into_bytes()
        };
        let capture = |recorder: &mut MarketRecorder, symbol: &str, at: DateTime<Utc>| {
            let raw = recorder
                .capture_raw("dxlink", "application/json", at, payload(symbol))
                .unwrap();
            recorder.normalize_dxlink(&raw).unwrap()
        };

        assert_eq!(capture(&mut recorder, "AMD", started), 1);
        assert_eq!(
            capture(&mut recorder, "AMD", started + chrono::Duration::seconds(1)),
            0
        );
        assert_eq!(
            capture(&mut recorder, "AMD", started + chrono::Duration::seconds(5)),
            1
        );
        assert_eq!(capture(&mut recorder, "SPY", started), 1);
        assert_eq!(
            capture(&mut recorder, "SPY", started + chrono::Duration::seconds(1)),
            1
        );
        assert_eq!(recorder.metrics().sampled_events_discarded, 1);
    }

    #[test]
    fn disconnect_and_reconnect_are_counted_and_persisted() {
        let directory = tempdir().unwrap();
        let mut recorder = recorder(directory.path());
        let now = Utc::now();
        recorder
            .record_health("DISCONNECTED", "transport", now)
            .unwrap();
        recorder
            .record_health("RECONNECTED", "websocket-reopened", now)
            .unwrap();
        assert_eq!(recorder.metrics().disconnects, 1);
        assert_eq!(recorder.metrics().reconnects, 1);
        drop(recorder);

        let states = journal::JournalReader::open(directory.path().join("normalized.t6j"))
            .unwrap()
            .read_all()
            .unwrap()
            .into_iter()
            .map(|record| record.to_event().unwrap().payload["state"].clone())
            .collect::<Vec<_>>();
        assert_eq!(
            states,
            vec![
                serde_json::json!("DISCONNECTED"),
                serde_json::json!("RECONNECTED")
            ]
        );
    }

    #[test]
    fn recent_payload_repetition_index_is_strictly_bounded() {
        let mut digests = HashSet::new();
        let mut order = VecDeque::new();
        for index in 0..(RECENT_PAYLOAD_DIGEST_LIMIT + 10) {
            let digest: [u8; 32] = Sha256::digest(index.to_le_bytes()).into();
            assert!(observe_recent_digest(&mut digests, &mut order, digest));
        }
        assert_eq!(digests.len(), RECENT_PAYLOAD_DIGEST_LIMIT);
        assert_eq!(order.len(), RECENT_PAYLOAD_DIGEST_LIMIT);
        let evicted: [u8; 32] = Sha256::digest(0_usize.to_le_bytes()).into();
        assert!(observe_recent_digest(&mut digests, &mut order, evicted));
        assert_eq!(digests.len(), RECENT_PAYLOAD_DIGEST_LIMIT);
    }
}
