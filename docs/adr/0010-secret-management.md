# ADR-0010: Secret management

- **Status:** ACCEPTED
- **Decision:** Secrets are supplied at runtime by environment-specific secret injection and exposed only to the process that requires the capability. Secret values are never serialized, logged, journaled, or included in configuration hashes.
- **Reason:** Research and shadow processes must remain physically unable to submit orders.
- **Consequence:** `.env` and `secrets/` are ignored, but production secret delivery must not depend on repository files.

