use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    sync::watch,
};

pub const SNAPSHOT_TRANSPORT_SCHEMA_VERSION: u16 = 1;
pub const MAX_SNAPSHOT_FRAME_BYTES: usize = 64 * 1024 * 1024;

/// One atomic latest-state generation. It is presentation state, not durable evidence: journals
/// and checkpoints remain the recovery authority. Symbol values intentionally omit portfolio-wide
/// collections; the projection server merges those fields from `base` when serving a symbol.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectionSnapshot {
    pub schema_version: u16,
    pub generation: u64,
    pub run_id: String,
    pub generated_at: DateTime<Utc>,
    pub base: Value,
    pub views: BTreeMap<String, Value>,
}

impl ProjectionSnapshot {
    #[must_use]
    pub fn new(
        generation: u64,
        run_id: String,
        generated_at: DateTime<Utc>,
        base: Value,
        views: BTreeMap<String, Value>,
    ) -> Self {
        Self {
            schema_version: SNAPSHOT_TRANSPORT_SCHEMA_VERSION,
            generation,
            run_id,
            generated_at,
            base,
            views,
        }
    }

    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.schema_version == SNAPSHOT_TRANSPORT_SCHEMA_VERSION
            && self.generation > 0
            && !self.run_id.trim().is_empty()
            && self.base.is_object()
            && self.views.values().all(Value::is_object)
    }

    /// Returns whether this generation may atomically replace the active generation.
    #[must_use]
    pub fn is_newer_than(&self, active: &Self) -> bool {
        if self.run_id == active.run_id {
            self.generation > active.generation
        } else {
            self.generated_at > active.generated_at
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotPublisherStats {
    pub submitted_count: u64,
    pub last_delivered_generation: u64,
    pub delivered_count: u64,
    pub replaced_obsolete_generations: u64,
    pub successful_connections: u64,
    pub reconnect_count: u64,
    pub transport_errors: u64,
}

/// Non-blocking engine-side latest-state publisher. `watch` has capacity one by construction:
/// replacing a pending generation never queues stale presentation work behind the market loop.
#[derive(Clone)]
pub struct SnapshotPublisher {
    sender: watch::Sender<Option<Arc<ProjectionSnapshot>>>,
    submitted: Arc<AtomicU64>,
    last_delivered: Arc<AtomicU64>,
    delivered_count: Arc<AtomicU64>,
    replaced: Arc<AtomicU64>,
    successful_connections: Arc<AtomicU64>,
    reconnect_count: Arc<AtomicU64>,
    errors: Arc<AtomicU64>,
}

impl SnapshotPublisher {
    #[must_use]
    pub fn spawn(socket_path: PathBuf) -> Self {
        let (sender, receiver) = watch::channel(None);
        let publisher = Self {
            sender,
            submitted: Arc::new(AtomicU64::new(0)),
            last_delivered: Arc::new(AtomicU64::new(0)),
            delivered_count: Arc::new(AtomicU64::new(0)),
            replaced: Arc::new(AtomicU64::new(0)),
            successful_connections: Arc::new(AtomicU64::new(0)),
            reconnect_count: Arc::new(AtomicU64::new(0)),
            errors: Arc::new(AtomicU64::new(0)),
        };
        tokio::spawn(run_publisher(
            socket_path,
            receiver,
            Arc::clone(&publisher.last_delivered),
            Arc::clone(&publisher.delivered_count),
            Arc::clone(&publisher.successful_connections),
            Arc::clone(&publisher.reconnect_count),
            Arc::clone(&publisher.errors),
        ));
        publisher
    }

    pub fn publish(&self, snapshot: Arc<ProjectionSnapshot>) {
        self.submitted.fetch_add(1, Ordering::Relaxed);
        if self
            .sender
            .borrow()
            .as_ref()
            .is_some_and(|pending| pending.generation > self.last_delivered.load(Ordering::Acquire))
        {
            self.replaced.fetch_add(1, Ordering::Relaxed);
        }
        self.sender.send_replace(Some(snapshot));
    }

    #[must_use]
    pub fn stats(&self) -> SnapshotPublisherStats {
        SnapshotPublisherStats {
            submitted_count: self.submitted.load(Ordering::Relaxed),
            last_delivered_generation: self.last_delivered.load(Ordering::Acquire),
            delivered_count: self.delivered_count.load(Ordering::Relaxed),
            replaced_obsolete_generations: self.replaced.load(Ordering::Relaxed),
            successful_connections: self.successful_connections.load(Ordering::Relaxed),
            reconnect_count: self.reconnect_count.load(Ordering::Relaxed),
            transport_errors: self.errors.load(Ordering::Relaxed),
        }
    }
}

async fn run_publisher(
    socket_path: PathBuf,
    mut receiver: watch::Receiver<Option<Arc<ProjectionSnapshot>>>,
    last_delivered: Arc<AtomicU64>,
    delivered_count: Arc<AtomicU64>,
    successful_connections: Arc<AtomicU64>,
    reconnect_count: Arc<AtomicU64>,
    errors: Arc<AtomicU64>,
) {
    let mut stream = None;
    let mut has_connected = false;
    while receiver.changed().await.is_ok() {
        loop {
            if stream.is_none() {
                match UnixStream::connect(&socket_path).await {
                    Ok(connected) => {
                        stream = Some(connected);
                        successful_connections.fetch_add(1, Ordering::Relaxed);
                        if has_connected {
                            reconnect_count.fetch_add(1, Ordering::Relaxed);
                        }
                        has_connected = true;
                    }
                    Err(_) => {
                        errors.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            // Connection establishment deliberately precedes serialization. While the consumer is
            // unavailable the watch channel keeps only the newest Arc, so no CPU is spent encoding
            // presentation generations that cannot be delivered.
            if stream.is_none() {
                tokio::select! {
                    changed = receiver.changed() => {
                        if changed.is_err() {
                            return;
                        }
                    }
                    () = tokio::time::sleep(Duration::from_millis(250)) => {}
                }
                continue;
            }
            let Some(snapshot) = receiver.borrow_and_update().clone() else {
                break;
            };
            let encoded = match serde_json::to_vec(snapshot.as_ref()) {
                Ok(encoded) if encoded.len() <= MAX_SNAPSHOT_FRAME_BYTES => encoded,
                _ => {
                    errors.fetch_add(1, Ordering::Relaxed);
                    break;
                }
            };
            if let Some(connected) = stream.as_mut() {
                if write_snapshot_frame(connected, &encoded).await.is_ok() {
                    last_delivered.store(snapshot.generation, Ordering::Release);
                    delivered_count.fetch_add(1, Ordering::Relaxed);
                    break;
                }
                stream = None;
                errors.fetch_add(1, Ordering::Relaxed);
            }
            tokio::select! {
                changed = receiver.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
                () = tokio::time::sleep(Duration::from_millis(250)) => {}
            }
        }
    }
}

/// Writes one length-delimited projection snapshot to a Unix stream.
///
/// # Errors
///
/// Returns an I/O error if the frame is oversized or the stream cannot be written.
pub async fn write_snapshot_frame(stream: &mut UnixStream, encoded: &[u8]) -> io::Result<()> {
    let length = u32::try_from(encoded.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "snapshot frame is too large"))?;
    stream.write_all(&length.to_be_bytes()).await?;
    stream.write_all(encoded).await
}

/// Reads and validates one bounded length-prefixed snapshot.
///
/// # Errors
///
/// Returns an I/O error when framing is incomplete, oversized, malformed, or fails the transport
/// schema contract.
pub async fn read_snapshot_frame(
    stream: &mut UnixStream,
) -> io::Result<Option<ProjectionSnapshot>> {
    let mut length = [0_u8; 4];
    match stream.read_exact(&mut length).await {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let length = usize::try_from(u32::from_be_bytes(length))
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid snapshot length"))?;
    if length == 0 || length > MAX_SNAPSHOT_FRAME_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "snapshot frame is outside the bounded size",
        ));
    }
    let mut bytes = vec![0_u8; length];
    stream.read_exact(&mut bytes).await?;
    let snapshot = serde_json::from_slice::<ProjectionSnapshot>(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if !snapshot.is_valid() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "snapshot failed its transport contract",
        ));
    }
    Ok(Some(snapshot))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frame_round_trip_preserves_atomic_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("projection.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let expected = ProjectionSnapshot::new(
            7,
            "run-1".to_owned(),
            Utc::now(),
            serde_json::json!({"symbol":"SPY"}),
            BTreeMap::from([("AMD".to_owned(), serde_json::json!({"symbol":"AMD"}))]),
        );
        let encoded = serde_json::to_vec(&expected).unwrap();
        let sender = tokio::spawn(async move {
            let mut stream = UnixStream::connect(socket).await.unwrap();
            write_snapshot_frame(&mut stream, &encoded).await.unwrap();
        });
        let (mut stream, _) = listener.accept().await.unwrap();
        let actual = read_snapshot_frame(&mut stream).await.unwrap().unwrap();
        sender.await.unwrap();
        assert_eq!(actual.generation, 7);
        assert_eq!(actual.base["symbol"], "SPY");
        assert_eq!(actual.views["AMD"]["symbol"], "AMD");
    }

    #[tokio::test]
    async fn oversized_frame_is_rejected_before_allocation() {
        let (mut writer, mut reader) = UnixStream::pair().unwrap();
        let task = tokio::spawn(async move {
            let length = u32::try_from(MAX_SNAPSHOT_FRAME_BYTES + 1).unwrap();
            writer.write_all(&length.to_be_bytes()).await.unwrap();
        });
        let error = read_snapshot_frame(&mut reader).await.unwrap_err();
        task.await.unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[tokio::test]
    async fn publisher_stats_separate_generation_identity_from_delivery_count() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("publisher.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let publisher = SnapshotPublisher::spawn(socket);
        publisher.publish(Arc::new(ProjectionSnapshot::new(
            42,
            "run-42".to_owned(),
            Utc::now(),
            serde_json::json!({"symbol":"SPY"}),
            BTreeMap::new(),
        )));
        let (mut stream, _) = listener.accept().await.unwrap();
        let received = read_snapshot_frame(&mut stream).await.unwrap().unwrap();
        assert_eq!(received.generation, 42);
        for _ in 0..50 {
            if publisher.stats().delivered_count == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let stats = publisher.stats();
        assert_eq!(stats.submitted_count, 1);
        assert_eq!(stats.last_delivered_generation, 42);
        assert_eq!(stats.delivered_count, 1);
        assert_eq!(stats.successful_connections, 1);
        assert_eq!(stats.reconnect_count, 0);
    }
}
