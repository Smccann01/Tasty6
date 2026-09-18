# ADR-0001: Runtime and language

- **Status:** ACCEPTED
- **Decision:** Rust 1.94, edition 2024, for authoritative event processing, replay, simulation, risk, and execution state. Python 3.12 may be added later for offline research and model training through versioned artifacts.
- **Reason:** Rust provides deterministic ownership, bounded concurrency, strong domain types, and sufficient latency headroom without a garbage-collection pause path.
- **Consequence:** Python models cannot directly mutate authoritative engine state.

