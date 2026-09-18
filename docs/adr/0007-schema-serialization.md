# ADR-0007: Schema serialization and evolution

- **Status:** ACCEPTED
- **Decision:** Versioned, tagged JSON is the initial canonical event representation inside framed journal records. Binary payloads are Base64 encoded in new JSON frame bodies; readers also accept the legacy byte-array representation. Readers reject unknown versions. Historical adapters are explicit and versioned.
- **Reason:** JSON is debuggable and interoperable during the first vertical slice; framing avoids newline and truncation ambiguity.
- **Consequence:** Build 12 must verify throughput. A binary encoding may supersede this ADR only with replay-equivalence and migration evidence.
