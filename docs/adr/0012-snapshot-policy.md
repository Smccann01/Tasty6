# ADR-0012: Snapshot persistence

- **Status:** ACCEPTED
- **Decision:** Normalized market events are authoritative. Market snapshots are deterministic derived events and may be persisted for acceleration, but must be discardable and reproducible from normalized input plus code and configuration versions.
- **Reason:** Research speed should not create a second source of truth.
- **Consequence:** Raw and normalized replay must reproduce equivalent downstream snapshots.

