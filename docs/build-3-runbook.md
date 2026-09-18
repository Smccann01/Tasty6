# Build 3 Mover Qualification Runbook

Build 3 adds deterministic, point-in-time mover observations. It has no broker-write capability and cannot submit orders.

## Prerequisites

Both prerequisite directories must contain verified `qualification-complete.json` markers and checksum manifests:

```text
Build 2A raw replay qualification
Build 2B normalized replay qualification
```

Build 2B automatically invokes the Build 3 harness after it records PASS. A manual run uses:

```bash
scripts/qualify-build3-movers.sh \
  data/replay/golden-session-YYYYMMDD-SPY \
  data/replay/normalized-session-YYYYMMDD-SPY
```

## Evidence produced

The harness runs the same release executable over the raw-path and normalized-path snapshot streams and creates:

```text
raw-path/movers.t6j
raw-path/movers.manifest.json
raw-path/mover-report.json
normalized-path/movers.t6j
normalized-path/movers.manifest.json
normalized-path/mover-report.json
authoritative-ui-view.json
checksums.sha256
qualification-complete.json
qualification-complete.sha256
```

The comparison hash excludes run-specific event, snapshot, and observation IDs but includes timestamps, symbols, windows, every research metric, ranks, status, and reason codes. This proves research equivalence without discarding required lineage from the authoritative journals.

## Acceptance

Build 3 passes only when:

- both prerequisite markers and checksum bundles verify;
- both mover journals verify against their manifests;
- observation counts match;
- lineage-neutral ranking hashes match exactly;
- all output checksums verify;
- the final completion marker records `PASS` atomically.

Only after the marker verifies does the harness atomically publish `authoritative-ui-view.json` to the browser's development and built runtime locations. The production UI polls that same-origin projection and never falls back to synthetic data.

If any condition fails, no completion marker is published and Build 4 remains closed.
