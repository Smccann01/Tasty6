# Build 2B Normalized Replay Runbook

Build 2B consumes canonical normalized events directly. It never invokes a broker adapter or normalizer.

## Manual equivalence smoke test

The raw replay must use the same bounded-contract configuration as the capture:

```bash
tasty6-replay raw session/raw.t6j \
  --output-dir replay/raw \
  --max-contracts 12 \
  --speed max

tasty6-replay normalized session/normalized.t6j \
  --output-dir replay/normalized \
  --raw-report replay/raw/replay-report.json \
  --speed max

tasty6-replay compare replay/raw replay/normalized
```

Full snapshots retain their original lineage and operational health. The equivalence hash uses the point-in-time market/reference projection and excludes run-specific IDs, recorder-only health transitions, and replay delivery time. No price, quote, trade, Greek, summary, reference payload, or original receive timestamp is excluded.

## Complete-session qualification

Build 2A automatically chains Build 2B after publishing its own verified PASS. The standalone command is:

```bash
scripts/qualify-build2b-replay.sh \
  data/recordings/session-YYYYMMDD-SPY \
  data/replay/golden-session-YYYYMMDD-SPY
```

The wrapper re-verifies Build 1 and Build 2A checksums, runs normalized replay twice, verifies all journals, compares both normalized runs to the raw golden projection, and publishes a completion marker only after every check passes.
