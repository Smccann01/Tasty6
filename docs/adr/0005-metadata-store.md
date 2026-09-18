# ADR-0005: Metadata and projection store

- **Status:** ACCEPTED
- **Decision:** SQLite in WAL mode stores rebuildable metadata, indexes, checkpoints, and evidence-ledger projections. The append-only journal remains authoritative.
- **Reason:** SQLite is transactional, portable, inspectable, and appropriate for the initial single-host modular monolith.
- **Consequence:** Deleting the projection database must be recoverable by replaying authoritative events.

