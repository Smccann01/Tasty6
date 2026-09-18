# ADR-0006: Compression

- **Status:** ACCEPTED
- **Decision:** Active segments remain uncompressed. Finalized segments are eligible for Zstandard compression; manifests store compressed and uncompressed digests and sizes.
- **Reason:** Active append safety is separated from archival efficiency.
- **Consequence:** Compression and restoration round trips are part of Build 0B qualification.

