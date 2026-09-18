# Build 2A Raw Replay Runbook

Build 2A may be implemented and smoke-tested before Build 1 qualification, but its acceptance gate remains closed until a verified complete Build 1 session exists.

## Build release tools

Do not rebuild or replace the frozen Build 1 recorder used by the scheduled capture. Build only the new replay tools:

```bash
cargo build --release -p tasty6-replay-app -p tasty6-journal-cli
```

## Smoke replay

```bash
target/release/tasty6-replay raw \
  data/recordings/build1-final-smoke-20260915/raw.t6j \
  --output-dir data/replay/manual-smoke \
  --symbol SPY \
  --max-contracts 12 \
  --speed max
```

The output directory contains:

- `canonical.t6j`
- `canonical.manifest.json`
- `snapshots.t6j`
- `snapshots.manifest.json`
- `replay-report.json`

Replay refuses to mix a different source, executable, speed, or fault plan into an existing output directory.

## Replay speeds

`--speed` accepts `one`, `five`, `ten`, `fifty`, `max`, and `step`. Original receive timestamps remain unchanged at every speed. In `step` mode, press Enter to deliver each raw record.

## Deterministic faults

The raw command supports:

```text
--duplicate-event SEQUENCE
--drop-event SEQUENCE
--delay-event SEQUENCE:MILLISECONDS
--reorder-events FIRST:SECOND
--disconnect SEQUENCE
--corrupt-segment
--restart-at SEQUENCE
```

`--corrupt-segment` must fail before publishing `replay-report.json`. Arbitrary reorder testing uses the bounded buffered path; normal and all other replay modes use bounded-memory streaming.

## Golden-session qualification

After Build 1 produces its atomic verified completion marker:

```bash
scripts/qualify-build2a-replay.sh \
  data/recordings/session-YYYYMMDD-SPY
```

The scheduled Build 1 wrapper chains this command automatically after its own PASS. Set `TASTY6_CHAIN_BUILD2A=0` only when intentionally running Build 1 qualification without the dependent replay gate.

The qualification first re-verifies the Build 1 completion and artifact checksum manifests. It then performs two independent raw replays, verifies both output journals against their manifests, requires identical deterministic reports, freezes the golden report, checksums every evidence artifact and tool, and only then publishes `qualification-complete.json`.

Do not mark Build 2A accepted or begin Build 2B until that completion marker exists and records `result: PASS`.
