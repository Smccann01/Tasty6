use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use tasty6_core::{EventEnvelope, EventId, SessionId, SnapshotId, canonical_json};

pub const COMPACT_SNAPSHOT_FORMAT: &str = "REBUILD_FROM_CANONICAL_V1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarketSnapshot {
    pub snapshot_id: SnapshotId,
    pub session_id: SessionId,
    pub snapshot_sequence: u64,
    pub triggering_event_id: EventId,
    pub as_of: chrono::DateTime<chrono::Utc>,
    pub symbols: Arc<BTreeMap<String, SymbolState>>,
    pub reference: Arc<BTreeMap<String, Value>>,
    pub data_health: Option<DataHealthState>,
}

/// Compact persisted proof for a snapshot whose full state is deterministically rebuilt from the
/// paired canonical event stream. This prevents quadratic full-state journal growth.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PersistedSnapshotEvidence {
    pub storage_format: String,
    pub snapshot_id: SnapshotId,
    pub session_id: SessionId,
    pub snapshot_sequence: u64,
    pub triggering_event_id: EventId,
    pub as_of: chrono::DateTime<chrono::Utc>,
    pub full_snapshot_sha256: String,
}

/// Produces a compact, checksummed persistence record for a full in-memory snapshot.
///
/// # Errors
///
/// Returns a serialization error if canonical snapshot hashing fails.
pub fn snapshot_evidence(
    snapshot: &MarketSnapshot,
) -> Result<PersistedSnapshotEvidence, SnapshotRestoreError> {
    Ok(PersistedSnapshotEvidence {
        storage_format: COMPACT_SNAPSHOT_FORMAT.to_owned(),
        snapshot_id: snapshot.snapshot_id,
        session_id: snapshot.session_id,
        snapshot_sequence: snapshot.snapshot_sequence,
        triggering_event_id: snapshot.triggering_event_id,
        as_of: snapshot.as_of,
        full_snapshot_sha256: hex::encode(Sha256::digest(canonical_json(snapshot)?)),
    })
}

/// Rebuilds a compact snapshot from its paired canonical event, while accepting and validating
/// legacy full-state records for deterministic migration.
///
/// # Errors
///
/// Returns an error for malformed evidence, lineage mismatch, checksum mismatch, or builder failure.
pub fn restore_snapshot(
    builder: &mut SnapshotBuilder,
    canonical_event: &EventEnvelope,
    persisted_payload: Value,
) -> Result<MarketSnapshot, SnapshotRestoreError> {
    restore_snapshot_internal(builder, canonical_event, persisted_payload, true)
}

/// Rebuilds a snapshot and verifies journal lineage without re-hashing the full accumulated state.
/// The paired journals already protect both records with frame checksums; use [`restore_snapshot`]
/// for explicit full-state checksum audits.
///
/// # Errors
///
/// Returns an error for malformed evidence, lineage mismatch, or builder failure.
pub fn restore_snapshot_fast(
    builder: &mut SnapshotBuilder,
    canonical_event: &EventEnvelope,
    persisted_payload: Value,
) -> Result<MarketSnapshot, SnapshotRestoreError> {
    restore_snapshot_internal(builder, canonical_event, persisted_payload, false)
}

fn restore_snapshot_internal(
    builder: &mut SnapshotBuilder,
    canonical_event: &EventEnvelope,
    persisted_payload: Value,
    verify_full_hash: bool,
) -> Result<MarketSnapshot, SnapshotRestoreError> {
    let rebuilt = builder.apply(canonical_event)?;
    if persisted_payload
        .get("storage_format")
        .and_then(Value::as_str)
        == Some(COMPACT_SNAPSHOT_FORMAT)
    {
        let evidence: PersistedSnapshotEvidence = serde_json::from_value(persisted_payload)?;
        if evidence.snapshot_id != rebuilt.snapshot_id
            || evidence.session_id != rebuilt.session_id
            || evidence.snapshot_sequence != rebuilt.snapshot_sequence
            || evidence.triggering_event_id != rebuilt.triggering_event_id
            || evidence.as_of != rebuilt.as_of
        {
            return Err(SnapshotRestoreError::LineageMismatch);
        }
        if verify_full_hash {
            let digest = hex::encode(Sha256::digest(canonical_json(&rebuilt)?));
            if digest != evidence.full_snapshot_sha256 {
                return Err(SnapshotRestoreError::ChecksumMismatch);
            }
        }
        return Ok(rebuilt);
    }
    let legacy: MarketSnapshot = serde_json::from_value(persisted_payload)?;
    if legacy != rebuilt {
        return Err(SnapshotRestoreError::LegacyStateMismatch);
    }
    Ok(legacy)
}

/// Lineage-neutral state used to prove raw/normalized downstream equivalence.
/// Operational health and run-specific IDs remain in [`MarketSnapshot`] but are intentionally
/// excluded here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DownstreamSnapshot {
    pub as_of: chrono::DateTime<chrono::Utc>,
    pub symbols: Arc<BTreeMap<String, SymbolState>>,
    pub reference: Arc<BTreeMap<String, Value>>,
}

impl MarketSnapshot {
    #[must_use]
    pub fn downstream_projection(&self) -> DownstreamSnapshot {
        DownstreamSnapshot {
            as_of: self.as_of,
            symbols: self.symbols.clone(),
            reference: self.reference.clone(),
        }
    }
}

#[must_use]
pub fn is_downstream_event(event_type: &str) -> bool {
    matches!(
        event_type,
        "MARKET_QUOTE"
            | "MARKET_TRADE"
            | "MARKET_GREEKS"
            | "MARKET_SUMMARY"
            | "EQUITY_SESSION_STATE"
            | "UNDERLYING_TRADING_METADATA"
            | "UNDERLYING_QUOTE_SNAPSHOT"
            | "MOVER_UNIVERSE_SELECTED"
            | "BOUNDED_OPTION_CHAIN_SELECTED"
    )
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SymbolState {
    pub quote: Option<Value>,
    pub trade: Option<Value>,
    pub greeks: Option<Value>,
    pub summary: Option<Value>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct DataHealthState {
    pub state: String,
    pub reason: String,
    pub event_id: EventId,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SnapshotBuilder {
    sequence: u64,
    symbols: Arc<BTreeMap<String, SymbolState>>,
    reference: Arc<BTreeMap<String, Value>>,
    data_health: Option<DataHealthState>,
    symbol_filter: Option<BTreeSet<String>>,
}

impl SnapshotBuilder {
    /// Creates a snapshot builder that retains market state only for an explicit symbol set.
    /// Sequence and event lineage remain identical to an unfiltered replay. This is intended for
    /// focused consumers such as mover discovery that do not need option-contract state.
    #[must_use]
    pub fn for_symbols(symbols: impl IntoIterator<Item = String>) -> Self {
        Self {
            symbol_filter: Some(
                symbols
                    .into_iter()
                    .map(|symbol| symbol.trim().to_ascii_uppercase())
                    .filter(|symbol| !symbol.is_empty())
                    .collect(),
            ),
            ..Self::default()
        }
    }

    /// Applies one canonical event and returns a new immutable point-in-time snapshot.
    ///
    /// # Errors
    ///
    /// Returns an error when a market event has no symbol or health fields are malformed.
    pub fn apply(&mut self, event: &EventEnvelope) -> Result<MarketSnapshot, SnapshotError> {
        match event.event_type.as_str() {
            "MARKET_QUOTE" | "MARKET_TRADE" | "MARKET_GREEKS" | "MARKET_SUMMARY" => {
                let symbol = event
                    .payload
                    .get("symbol")
                    .and_then(Value::as_str)
                    .filter(|symbol| !symbol.trim().is_empty())
                    .ok_or(SnapshotError::MissingSymbol)?;
                if self
                    .symbol_filter
                    .as_ref()
                    .is_some_and(|symbols| !symbols.contains(&symbol.to_ascii_uppercase()))
                {
                    self.sequence = self.sequence.saturating_add(1);
                    return Ok(self.snapshot(event));
                }
                let state = Arc::make_mut(&mut self.symbols)
                    .entry(symbol.to_owned())
                    .or_default();
                match event.event_type.as_str() {
                    "MARKET_QUOTE" => state.quote = Some(event.payload.clone()),
                    "MARKET_TRADE" => state.trade = Some(event.payload.clone()),
                    "MARKET_GREEKS" => state.greeks = Some(event.payload.clone()),
                    "MARKET_SUMMARY" => state.summary = Some(event.payload.clone()),
                    _ => unreachable!(),
                }
            }
            "MARKET_STREAM_HEALTH" => {
                self.data_health = Some(DataHealthState {
                    state: required_string(&event.payload, "state")?,
                    reason: required_string(&event.payload, "reason")?,
                    event_id: event.event_id,
                });
            }
            "EQUITY_SESSION_STATE"
            | "UNDERLYING_TRADING_METADATA"
            | "UNDERLYING_QUOTE_SNAPSHOT"
            | "MOVER_UNIVERSE_SELECTED"
            | "BOUNDED_OPTION_CHAIN_SELECTED" => {
                Arc::make_mut(&mut self.reference)
                    .insert(event.event_type.clone(), event.payload.clone());
            }
            _ => {}
        }
        self.sequence = self.sequence.saturating_add(1);
        Ok(self.snapshot(event))
    }

    fn snapshot(&self, event: &EventEnvelope) -> MarketSnapshot {
        MarketSnapshot {
            snapshot_id: SnapshotId::derived(&format!(
                "{}/snapshot/{}/{}",
                event.session_id, self.sequence, event.event_id
            )),
            session_id: event.session_id,
            snapshot_sequence: self.sequence,
            triggering_event_id: event.event_id,
            as_of: event.decision_timestamp,
            symbols: Arc::clone(&self.symbols),
            reference: Arc::clone(&self.reference),
            data_health: self.data_health.clone(),
        }
    }
}

fn required_string(payload: &Value, key: &'static str) -> Result<String, SnapshotError> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .ok_or(SnapshotError::MissingHealthField(key))
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum SnapshotError {
    #[error("normalized market event had no symbol")]
    MissingSymbol,
    #[error("health transition had no {0}")]
    MissingHealthField(&'static str),
}

#[derive(Debug, thiserror::Error)]
pub enum SnapshotRestoreError {
    #[error(transparent)]
    Snapshot(#[from] SnapshotError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("snapshot evidence lineage does not match its canonical event")]
    LineageMismatch,
    #[error("rebuilt snapshot checksum does not match persisted evidence")]
    ChecksumMismatch,
    #[error("legacy snapshot state does not match deterministic reconstruction")]
    LegacyStateMismatch,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use tasty6_core::{
        CURRENT_SCHEMA_VERSION, DerivedOrigin, OperatingMode, Origin, SystemConfig, hash_config,
    };

    fn event(kind: &str, payload: Value, sequence: u64) -> EventEnvelope {
        let event_id = EventId::derived(&format!("event-{sequence}"));
        EventEnvelope {
            event_id,
            event_type: kind.to_owned(),
            schema_version: CURRENT_SCHEMA_VERSION,
            session_id: SessionId::derived("snapshot-test"),
            causation_id: None,
            correlation_id: event_id,
            origin: Origin::Derived(DerivedOrigin {
                producer_component: "snapshot-test".to_owned(),
                producer_sequence: sequence,
            }),
            decision_timestamp: Utc
                .with_ymd_and_hms(2026, 9, 15, 14, 0, u32::try_from(sequence).unwrap())
                .unwrap(),
            config_hash: hash_config(&SystemConfig::baseline(OperatingMode::Replay)).unwrap(),
            code_version: "test".to_owned(),
            payload,
        }
    }

    #[test]
    fn snapshots_are_immutable_copies_with_stable_ids() {
        let quote = event(
            "MARKET_QUOTE",
            serde_json::json!({"symbol":"SPY","fields":{"bidPrice":650.0}}),
            1,
        );
        let trade = event(
            "MARKET_TRADE",
            serde_json::json!({"symbol":"SPY","fields":{"price":651.0}}),
            2,
        );
        let mut builder = SnapshotBuilder::default();
        let first = builder.apply(&quote).unwrap();
        let second = builder.apply(&trade).unwrap();
        assert!(first.symbols["SPY"].trade.is_none());
        assert!(second.symbols["SPY"].trade.is_some());

        let mut repeated = SnapshotBuilder::default();
        assert_eq!(first, repeated.apply(&quote).unwrap());
        assert_eq!(second, repeated.apply(&trade).unwrap());
    }

    #[test]
    fn compact_evidence_restores_exact_full_state() {
        let quote = event(
            "MARKET_QUOTE",
            serde_json::json!({"symbol":"SPY","fields":{"bidPrice":650.0}}),
            1,
        );
        let snapshot = SnapshotBuilder::default().apply(&quote).unwrap();
        let evidence = snapshot_evidence(&snapshot).unwrap();
        let restored = restore_snapshot(
            &mut SnapshotBuilder::default(),
            &quote,
            serde_json::to_value(evidence).unwrap(),
        )
        .unwrap();
        assert_eq!(restored, snapshot);
    }

    #[test]
    fn focused_builder_preserves_lineage_without_retaining_unrelated_symbols() {
        let spy = event(
            "MARKET_QUOTE",
            serde_json::json!({"symbol":"SPY","fields":{"bidPrice":650.0}}),
            1,
        );
        let option = event(
            "MARKET_QUOTE",
            serde_json::json!({"symbol":".SPY260918C650","fields":{"bidPrice":2.0}}),
            2,
        );
        let mut builder = SnapshotBuilder::for_symbols(["SPY".to_owned()]);

        let first = builder.apply(&spy).unwrap();
        let second = builder.apply(&option).unwrap();

        assert_eq!(first.snapshot_sequence, 1);
        assert_eq!(second.snapshot_sequence, 2);
        assert!(second.symbols.contains_key("SPY"));
        assert!(!second.symbols.contains_key(".SPY260918C650"));
        assert_eq!(second.triggering_event_id, option.event_id);
    }
}
