use crate::{
    MarketSnapshot, ReplayCounts, ReplayError, ReplayHashes, ReplaySourceError, ReplaySpeed,
    SnapshotBuilder, is_downstream_event,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::time::Duration;
use tasty6_core::{
    ConfigHash, EventEnvelope, OperatingMode, Origin, SessionId, SystemConfig, canonical_json,
    hash_config,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NormalizedReplayOptions {
    pub source_sha256: String,
    pub code_version: String,
    pub speed: ReplaySpeed,
    pub expected_downstream_snapshots_sha256: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct NormalizedReplayReport {
    pub schema_version: u16,
    pub replay_mode: String,
    pub source_sha256: String,
    pub config_hash: ConfigHash,
    pub code_version: String,
    pub speed: ReplaySpeed,
    pub source_session_ids: BTreeSet<SessionId>,
    pub source_config_hashes: BTreeSet<String>,
    pub source_code_versions: BTreeSet<String>,
    pub counts: ReplayCounts,
    pub hashes: ReplayHashes,
    pub expected_downstream_snapshots_sha256: Option<String>,
    pub downstream_equivalent: Option<bool>,
    pub timestamp_policy: String,
}

/// Replays already-normalized events directly into snapshots without invoking any broker adapter
/// or normalizer.
///
/// # Errors
///
/// Returns an error on invalid options, corrupt events, pacing, snapshot, or output failure.
pub fn replay_normalized_streaming<I, F, E>(
    events: I,
    options: &NormalizedReplayOptions,
    mut deliver: F,
    mut emit: E,
) -> Result<NormalizedReplayReport, ReplayError>
where
    I: IntoIterator<Item = Result<EventEnvelope, ReplaySourceError>>,
    F: FnMut(Duration, u64) -> Result<(), ReplayError>,
    E: FnMut(&EventEnvelope, &MarketSnapshot) -> Result<(), ReplayError>,
{
    validate_options(options)?;
    let config_hash = normalized_config_hash(options)?;
    let mut snapshot_builder = SnapshotBuilder::default();
    let mut event_hash = StreamHash::default();
    let mut snapshot_hash = StreamHash::default();
    let mut downstream_hash = StreamHash::default();
    let mut health_hash = StreamHash::default();
    let mut source_session_ids = BTreeSet::new();
    let mut source_config_hashes = BTreeSet::new();
    let mut source_code_versions = BTreeSet::new();
    let mut previous_time = None;
    let mut counts = ReplayCounts {
        input_records: 0,
        delivered_records: 0,
        normalized_events: 0,
        snapshots: 0,
        downstream_snapshots: 0,
        data_health_transitions: 0,
    };

    for event in events {
        let event = event?;
        event
            .validate()
            .map_err(|error| ReplayError::InvalidNormalizedEvent(error.to_string()))?;
        counts.input_records = counts.input_records.saturating_add(1);
        let receive_time = event_receive_time(&event);
        let delay = scaled_event_delay(previous_time, receive_time, options.speed);
        deliver(delay, counts.input_records)?;
        previous_time = Some(receive_time);
        counts.delivered_records = counts.delivered_records.saturating_add(1);
        counts.normalized_events = counts.normalized_events.saturating_add(1);
        source_session_ids.insert(event.session_id);
        source_config_hashes.insert(event.config_hash.0.clone());
        source_code_versions.insert(event.code_version.clone());

        let snapshot = snapshot_builder.apply(&event)?;
        event_hash.update(&event)?;
        snapshot_hash.update(&snapshot)?;
        counts.snapshots = counts.snapshots.saturating_add(1);
        if is_downstream_event(&event.event_type) {
            downstream_hash.update(&snapshot.downstream_projection())?;
            counts.downstream_snapshots = counts.downstream_snapshots.saturating_add(1);
        }
        if event.event_type == "MARKET_STREAM_HEALTH" {
            health_hash.update(&event)?;
            counts.data_health_transitions = counts.data_health_transitions.saturating_add(1);
        }
        emit(&event, &snapshot)?;
    }

    let hashes = ReplayHashes {
        normalized_events_sha256: event_hash.finish(),
        snapshots_sha256: snapshot_hash.finish(),
        downstream_snapshots_sha256: downstream_hash.finish(),
        data_health_transitions_sha256: health_hash.finish(),
    };
    let downstream_equivalent = options
        .expected_downstream_snapshots_sha256
        .as_ref()
        .map(|expected| expected == &hashes.downstream_snapshots_sha256);
    Ok(NormalizedReplayReport {
        schema_version: 1,
        replay_mode: "NORMALIZED".to_owned(),
        source_sha256: options.source_sha256.clone(),
        config_hash,
        code_version: options.code_version.clone(),
        speed: options.speed,
        source_session_ids,
        source_config_hashes,
        source_code_versions,
        counts,
        hashes,
        expected_downstream_snapshots_sha256: options.expected_downstream_snapshots_sha256.clone(),
        downstream_equivalent,
        timestamp_policy:
            "ORIGINAL_RECEIVE_TIMESTAMP; DELIVERY_TIME_EXCLUDED_FROM_ARTIFACTS_AND_HASHES"
                .to_owned(),
    })
}

#[must_use]
pub fn event_receive_time(event: &EventEnvelope) -> DateTime<Utc> {
    match &event.origin {
        Origin::Market(origin) => origin.receive_timestamp,
        Origin::Derived(_) => event.decision_timestamp,
    }
}

#[must_use]
pub fn scaled_event_delay(
    previous: Option<DateTime<Utc>>,
    current: DateTime<Utc>,
    speed: ReplaySpeed,
) -> Duration {
    let base = previous
        .and_then(|previous| (current - previous).to_std().ok())
        .unwrap_or_default();
    speed
        .divisor()
        .map_or(Duration::ZERO, |divisor| base / divisor)
}

/// Computes the semantic configuration hash for normalized replay.
///
/// # Errors
///
/// Returns an error if the configuration cannot be represented as canonical JSON.
pub fn normalized_config_hash(
    options: &NormalizedReplayOptions,
) -> Result<ConfigHash, serde_json::Error> {
    let mut config = SystemConfig::baseline(OperatingMode::Replay);
    config
        .settings
        .insert("replay_mode".to_owned(), json!("NORMALIZED"));
    config
        .settings
        .insert("source_sha256".to_owned(), json!(options.source_sha256));
    hash_config(&config)
}

fn validate_options(options: &NormalizedReplayOptions) -> Result<(), ReplayError> {
    for digest in std::iter::once(&options.source_sha256)
        .chain(options.expected_downstream_snapshots_sha256.iter())
    {
        if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(ReplayError::InvalidSourceDigest);
        }
    }
    if options.code_version.trim().is_empty() {
        return Err(ReplayError::InvalidCodeVersion);
    }
    Ok(())
}

#[derive(Default)]
struct StreamHash(Sha256);

impl StreamHash {
    fn update<T: Serialize>(&mut self, item: &T) -> Result<(), serde_json::Error> {
        let bytes = canonical_json(item)?;
        self.0
            .update(u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_le_bytes());
        self.0.update(bytes);
        Ok(())
    }

    fn finish(self) -> String {
        hex::encode(self.0.finalize())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use tasty6_core::{CURRENT_SCHEMA_VERSION, DerivedOrigin, EventId, Origin, SessionId};

    fn events() -> Vec<EventEnvelope> {
        [
            (
                "MARKET_STREAM_HEALTH",
                json!({"state":"CONNECTED","reason":"test"}),
            ),
            (
                "MARKET_QUOTE",
                json!({"symbol":"SPY","fields":{"bidPrice":650.0,"askPrice":650.1}}),
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (event_type, payload))| {
            let sequence = u64::try_from(index + 1).unwrap();
            let id = EventId::derived(&format!("normalized-{sequence}"));
            EventEnvelope {
                event_id: id,
                event_type: event_type.to_owned(),
                schema_version: CURRENT_SCHEMA_VERSION,
                session_id: SessionId::derived("normalized-session"),
                causation_id: None,
                correlation_id: id,
                origin: Origin::Derived(DerivedOrigin {
                    producer_component: "test".to_owned(),
                    producer_sequence: sequence,
                }),
                decision_timestamp: Utc
                    .with_ymd_and_hms(2026, 9, 15, 14, 0, u32::try_from(index).unwrap())
                    .unwrap(),
                config_hash: ConfigHash("a".repeat(64)),
                code_version: "source-test".to_owned(),
                payload,
            }
        })
        .collect()
    }

    fn options(speed: ReplaySpeed) -> NormalizedReplayOptions {
        NormalizedReplayOptions {
            source_sha256: "b".repeat(64),
            code_version: "replay-test".to_owned(),
            speed,
            expected_downstream_snapshots_sha256: None,
        }
    }

    #[test]
    fn normalized_replay_is_deterministic_and_bypasses_normalization() {
        let run = || {
            replay_normalized_streaming(
                events().into_iter().map(Ok),
                &options(ReplaySpeed::Max),
                |_, _| Ok(()),
                |_, _| Ok(()),
            )
            .unwrap()
        };
        let first = run();
        assert_eq!(first, run());
        assert_eq!(first.counts.normalized_events, 2);
        assert_eq!(first.counts.downstream_snapshots, 1);
    }

    #[test]
    fn delivery_speed_does_not_change_hashes() {
        let max = replay_normalized_streaming(
            events().into_iter().map(Ok),
            &options(ReplaySpeed::Max),
            |_, _| Ok(()),
            |_, _| Ok(()),
        )
        .unwrap();
        let one = replay_normalized_streaming(
            events().into_iter().map(Ok),
            &options(ReplaySpeed::One),
            |_, _| Ok(()),
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(max.hashes, one.hashes);
    }
}
