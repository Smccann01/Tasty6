# ADR-0004: Journal technology and format

- **Status:** ACCEPTED
- **Decision:** Local append-only framed segment files are authoritative. Each segment has a versioned header; each record is length-delimited and checksummed; finalized segments have a manifest and whole-segment digest.
- **Reason:** The format supports sequential throughput, exact recovery, corruption isolation, deterministic replay, and provider-native raw bytes.
- **Consequence:** Build 0B must prove partial-write recovery and exact-once projection rebuilding.

