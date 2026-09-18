# ADR-0011: Broker-write process boundary

- **Status:** ACCEPTED
- **Decision:** `tasty6-live-gateway` is the only executable allowed to link a write-capable broker adapter or receive broker-write credentials. Shadow gating is a separate executable and dependency graph.
- **Reason:** Capability absence is stronger than a runtime `live_enabled=false` flag.
- **Consequence:** Build and deployment checks must reject broker-write dependencies outside the live gateway.

