use crate::projection_transport::ProjectionSnapshot;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

const SCHEMA: &str = "
    PRAGMA foreign_keys = ON;
    PRAGMA temp_store = MEMORY;
    CREATE TABLE projection_snapshot (
        singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
        generation INTEGER NOT NULL,
        run_id TEXT NOT NULL,
        generated_at TEXT NOT NULL,
        base_json BLOB NOT NULL,
        payload_bytes INTEGER NOT NULL
    );
    CREATE TABLE projection_view (
        symbol TEXT PRIMARY KEY,
        generation INTEGER NOT NULL,
        view_json BLOB NOT NULL
    );
";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStateStats {
    pub accepted_generations: u64,
    pub obsolete_generations: u64,
    pub active_generation: Option<u64>,
    pub active_views: u64,
    pub payload_bytes: u64,
}

/// Single-owner transient projection database.
///
/// The connection is deliberately opened with `open_in_memory`: this is current-session state,
/// not evidence. A surrounding process owns fan-out and restart policy; no `SQLite` page, WAL, or
/// temporary table can reach a filesystem.
pub struct ProjectionMemoryStore {
    connection: Connection,
    accepted_generations: u64,
    obsolete_generations: u64,
}

impl ProjectionMemoryStore {
    /// Creates an empty, process-local `SQLite` database.
    ///
    /// # Errors
    ///
    /// Returns an error if the in-memory connection or schema cannot be initialized.
    pub fn open() -> Result<Self> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(SCHEMA)?;
        Ok(Self {
            connection,
            accepted_generations: 0,
            obsolete_generations: 0,
        })
    }

    /// Atomically replaces the latest snapshot when it is newer than the active generation.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid snapshot, serialization failure, or database failure.
    pub fn publish(&mut self, snapshot: &ProjectionSnapshot) -> Result<bool> {
        if !snapshot.is_valid() {
            bail!("projection snapshot failed the memory-store contract")
        }
        let current = self
            .connection
            .query_row(
                "SELECT run_id, generated_at, generation FROM projection_snapshot WHERE singleton=1",
                [],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()?;
        let replace = current
            .as_ref()
            .is_none_or(|(run_id, generated_at, generation)| {
                let generated_at = DateTime::parse_from_rfc3339(generated_at)
                    .map(|value| value.with_timezone(&Utc))
                    .unwrap_or(DateTime::<Utc>::MIN_UTC);
                let generation = u64::try_from(*generation).unwrap_or_default();
                snapshot.is_newer_than(&ProjectionSnapshot::new(
                    generation,
                    run_id.clone(),
                    generated_at,
                    Value::Object(serde_json::Map::new()),
                    BTreeMap::new(),
                ))
            });
        if !replace {
            self.obsolete_generations = self.obsolete_generations.saturating_add(1);
            return Ok(false);
        }
        let generation = i64::try_from(snapshot.generation)
            .context("projection generation exceeds SQLite integer range")?;
        let base = serde_json::to_vec(&snapshot.base)?;
        let mut encoded_views = Vec::with_capacity(snapshot.views.len());
        let mut payload_bytes = u64::try_from(base.len()).unwrap_or(u64::MAX);
        for (symbol, view) in &snapshot.views {
            let encoded = serde_json::to_vec(view)?;
            payload_bytes =
                payload_bytes.saturating_add(u64::try_from(encoded.len()).unwrap_or(u64::MAX));
            encoded_views.push((symbol, encoded));
        }
        let payload_bytes_sql = i64::try_from(payload_bytes)
            .context("projection payload exceeds SQLite integer range")?;
        let transaction = self.connection.transaction()?;
        transaction.execute("DELETE FROM projection_view", [])?;
        transaction.execute(
            "INSERT INTO projection_snapshot(singleton,generation,run_id,generated_at,base_json,payload_bytes)
             VALUES(1,?1,?2,?3,?4,?5)
             ON CONFLICT(singleton) DO UPDATE SET generation=excluded.generation,
             run_id=excluded.run_id, generated_at=excluded.generated_at,
             base_json=excluded.base_json, payload_bytes=excluded.payload_bytes",
            params![
                generation,
                snapshot.run_id,
                snapshot.generated_at.to_rfc3339(),
                base,
                payload_bytes_sql,
            ],
        )?;
        {
            let mut statement = transaction.prepare(
                "INSERT INTO projection_view(symbol,generation,view_json) VALUES(?1,?2,?3)",
            )?;
            for (symbol, encoded) in encoded_views {
                statement.execute(params![symbol, generation, encoded])?;
            }
        }
        transaction.commit()?;
        self.accepted_generations = self.accepted_generations.saturating_add(1);
        Ok(true)
    }

    /// Reconstructs the current atomic snapshot from the in-memory database.
    ///
    /// # Errors
    ///
    /// Returns an error if stored state cannot be queried, decoded, or validated.
    pub fn snapshot(&self) -> Result<Option<ProjectionSnapshot>> {
        let header = self
            .connection
            .query_row(
                "SELECT generation,run_id,generated_at,base_json FROM projection_snapshot WHERE singleton=1",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Vec<u8>>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((generation, run_id, generated_at, base)) = header else {
            return Ok(None);
        };
        let generation = u64::try_from(generation).context("stored generation is negative")?;
        let generated_at = DateTime::parse_from_rfc3339(&generated_at)
            .context("stored projection timestamp is invalid")?
            .with_timezone(&Utc);
        let base: Value = serde_json::from_slice(&base)?;
        let mut statement = self
            .connection
            .prepare("SELECT symbol,view_json FROM projection_view ORDER BY symbol")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
        })?;
        let mut views = BTreeMap::new();
        for row in rows {
            let (symbol, bytes) = row?;
            views.insert(symbol, serde_json::from_slice(&bytes)?);
        }
        Ok(Some(ProjectionSnapshot::new(
            generation,
            run_id,
            generated_at,
            base,
            views,
        )))
    }

    /// Returns bounded operational counters for the current in-memory state.
    ///
    /// # Errors
    ///
    /// Returns an error if the in-memory database cannot be queried.
    pub fn stats(&self) -> Result<LiveStateStats> {
        let active = self
            .connection
            .query_row(
                "SELECT generation,payload_bytes FROM projection_snapshot WHERE singleton=1",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )
            .optional()?;
        let active_views =
            self.connection
                .query_row("SELECT COUNT(*) FROM projection_view", [], |row| {
                    row.get::<_, i64>(0)
                })?;
        Ok(LiveStateStats {
            accepted_generations: self.accepted_generations,
            obsolete_generations: self.obsolete_generations,
            active_generation: active
                .as_ref()
                .and_then(|(generation, _)| u64::try_from(*generation).ok()),
            active_views: u64::try_from(active_views).unwrap_or_default(),
            payload_bytes: active
                .and_then(|(_, bytes)| u64::try_from(bytes).ok())
                .unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use serde_json::json;

    fn snapshot(generation: u64, second: u32) -> ProjectionSnapshot {
        ProjectionSnapshot::new(
            generation,
            "run-1".to_owned(),
            Utc.with_ymd_and_hms(2026, 9, 30, 17, 0, second).unwrap(),
            json!({"symbol":"SPY","generation":generation}),
            BTreeMap::from([(
                "AMD".to_owned(),
                json!({"symbol":"AMD","generation":generation}),
            )]),
        )
    }

    #[test]
    fn latest_generation_round_trips_without_files() {
        let mut store = ProjectionMemoryStore::open().unwrap();
        assert!(store.publish(&snapshot(1, 1)).unwrap());
        assert!(store.publish(&snapshot(2, 2)).unwrap());
        let restored = store.snapshot().unwrap().unwrap();
        assert_eq!(restored.generation, 2);
        assert_eq!(restored.views["AMD"]["generation"], 2);
        assert_eq!(store.stats().unwrap().active_views, 1);
    }

    #[test]
    fn obsolete_generation_cannot_replace_current_state() {
        let mut store = ProjectionMemoryStore::open().unwrap();
        assert!(store.publish(&snapshot(2, 2)).unwrap());
        assert!(!store.publish(&snapshot(1, 3)).unwrap());
        assert_eq!(store.snapshot().unwrap().unwrap().generation, 2);
        assert_eq!(store.stats().unwrap().obsolete_generations, 1);
    }
}
