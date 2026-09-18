# Build 1 Full-Session Qualification

Build 1 remains open until one SPY capture spans the authoritative tastytrade regular-session open through close. The recorder is read-only and has no broker-order API.

## Before the session

Confirm sufficient free disk space, GNOME Secret Service availability, and a clean build:

```bash
cargo build --release --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

For the scheduled 2026-09-16 run, use the repository-owned read-only readiness audit:

```bash
scripts/qualification-readiness.sh
```

It verifies the persistent timer, unlimited service timeout, user-manager lingering, Secret Service reachability, free space, release tools, qualification scripts, duplicate-recorder protection, AC suspend policy, schedule, and executable fingerprints. It does not read or print credentials.

After the service begins, monitor artifact growth and every chained gate with:

```bash
scripts/qualification-status.sh 20260916
```

This command is read-only. It reports the service PID/result, each atomic completion marker, journal sizes and modification times, and short sanitized tails of the qualification and user-service logs.

Start shortly before the 08:30 America/Chicago regular open and run through shortly after the 15:00 close. This 24,000-second window covers 08:25–15:05 when started at 08:25:

```bash
target/release/tasty6-recorder \
  --symbol SPY \
  --max-contracts 12 \
  --duration-seconds 24000 \
  --session-name session-YYYYMMDD-SPY
```

The recorder obtains the actual UTC open/close from tastytrade. Stale-input checks activate only inside that authoritative regular-session window.

## Acceptance audit

```bash
target/release/tasty6-session-audit \
  --raw data/recordings/session-YYYYMMDD-SPY/raw.t6j \
  --normalized data/recordings/session-YYYYMMDD-SPY/normalized.t6j \
  --option-contract-limit 12 \
  --report data/recordings/session-YYYYMMDD-SPY/acceptance-report.json \
  --require-complete-session
```

The command must report:

- `LOCAL_GAPS 0`
- `MALFORMED 0`
- `ORPHANED 0`
- at least one persisted integrity report
- `COMPLETE_SESSION true`
- final `PASS`
- `qualification-complete.json` exists, reports `artifact_checksums_verified: true`, and its companion checksum verifies

Then verify and finalize both segments:

```bash
target/release/tasty6-journal verify data/recordings/session-YYYYMMDD-SPY/raw.t6j
target/release/tasty6-journal verify data/recordings/session-YYYYMMDD-SPY/normalized.t6j
target/release/tasty6-journal finalize data/recordings/session-YYYYMMDD-SPY/raw.t6j data/recordings/session-YYYYMMDD-SPY/raw.manifest.json
target/release/tasty6-journal finalize data/recordings/session-YYYYMMDD-SPY/normalized.t6j data/recordings/session-YYYYMMDD-SPY/normalized.manifest.json
```

Do not begin Build 2A until the acceptance output and manifests are recorded in `docs/build-status.md`.

## Unattended wrapper

The repository also includes `scripts/qualify-build1-session.sh`. When started at 08:25 America/Chicago, it verifies at least 20 GiB of free space, takes a single-process lock, freezes copies of the exact release tools and wrapper into the session directory, and runs the recorder for the qualified 24,000-second window. It then produces the required machine-readable acceptance report, journal manifests, post-manifest verification, and relative-path SHA-256 checksums for a relocatable data/toolchain bundle. Only after every checksum verifies does it atomically publish `qualification-complete.json` and its checksum. Its output is appended to `qualification.log` inside the session directory. It contains no credentials and relies on the recorder's existing GNOME Secret Service integration.

The persistent user timer is `tasty6-qualification-20260916.timer`. Its service uses `TimeoutStartSec=infinity`; do not replace it with a default transient `systemd-run` service because the default 90-second timeout would terminate the full-session recorder.
