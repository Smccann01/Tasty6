# TastyCast V3.1 strike evidence campaign

The V3.1 campaign is a frozen, SHADOW-only comparison between the analytical first-passage
control and the empirical discrete-hazard challenger. The campaign manifest is
`config/strike-campaign-v3.1.json`; every compiled strike report carries its SHA-256 identity.

## Authority boundaries

- `gateEligible` may affect a qualified SOFT/HARD compatibility gate.
- `researchEligible` may enter bounded counterfactual research and grants no execution authority.
- Operating position pins and counterfactual research requests use separate files.
- Research roots use spare subscription capacity only. They never evict operating roots.
- A counterfactual whose option evidence is withdrawn is recorded as `CENSORED`, not as a win,
  loss, or zero-P&L completed trade.
- The regular session runner refuses any compatibility activation artifact and cannot promote a
  model automatically.

## Sampling and training

Counterfactual rejections are selected by a campaign-keyed SHA-256 ranking. One reach/debit and
one defend/credit candidate are selected when both strata exist; otherwise at most two candidates
come from the available stratum. Outcomes retain inclusion probabilities and sampling lineage.

Hazard training keeps all raw barrier evidence but admits one effective episode per trading date,
symbol, side, normalized distance, and 60-second decision bucket. The artifact reports both raw
and effective episode counts.

## Review schedule

Days 10 and 20 are descriptive interim looks with no promotion authority. Day 40 is the only
primary calibration-review checkpoint. Later daily reports mark the primary window closed rather
than waiting indefinitely for significance.

## Release and session preflight

After committing and building the exact release source:

```text
cargo build --release --workspace
scripts/pin-v31-release.sh
scripts/tasty6-v31-preflight.sh \
  --operating-pins /path/to/operating-pins.json \
  --research-pins /path/to/research-pins.json
```

The release pin command refuses dirty source. The market-session runner invokes the campaign
preflight automatically and fails closed unless the source identity, release binaries, learning
schema, prior-day challenger, SHADOW authority, read-only projection transport, separate pin
channels, and broker-write lock all pass.
