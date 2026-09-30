# Cleanup ownership inventory

Audited 2026-09-29. This inventory is the deletion gate for cleanup work: an item may be
removed only after its classification is supported by an owner, invocation path, or explicit
retirement decision. A missing reference in the primary application is not sufficient evidence.

## Classification policy

- `ACTIVE_RUNTIME`: invoked by an installed service or the current read-only/shadow session path.
- `OPERATOR_TOOL`: a documented or self-contained manual/batch workflow.
- `TEST_ONLY`: qualification, validation, replay, or test support with no production authority.
- `GENERATED_REBUILDABLE`: can be recreated from tracked source or durable evidence.
- `DURABLE_EVIDENCE`: immutable or operational evidence; never remove through source cleanup.
- `DEPRECATED`: retained compatibility surface with an explicit successor. No items are proven
  deprecated in this audit.
- `UNREFERENCED_CANDIDATE`: no service, script, README, or runbook reference was found. This is a
  review queue, not authorization to delete.

## Binary inventory

The workspace currently builds 41 binaries.

| Binary | Classification | Owner or invocation evidence |
|---|---|---|
| `tasty6-candidate-stream` | `OPERATOR_TOOL` | Complete simulation pipeline; morning readiness |
| `tasty6-candidates` | `OPERATOR_TOOL` | Build-status workflow; legacy/manual candidate evaluation |
| `tasty6-compatibility-qualify` | `ACTIVE_RUNTIME` | Pinned release and read-only market-session workflow |
| `tasty6-engine` | `OPERATOR_TOOL` | Complete simulation pipeline |
| `tasty6-fast-qualify` | `TEST_ONLY` | Wave qualification runbook |
| `tasty6-forecast-lookback` | `UNREFERENCED_CANDIDATE` | No service, script, README, or runbook reference found |
| `tasty6-forecast-sidecar` | `ACTIVE_RUNTIME` | Read-only market-session workflow |
| `tasty6-journal` | `ACTIVE_RUNTIME` | Session reporting plus qualification and replay workflows |
| `tasty6-label` | `OPERATOR_TOOL` | Simulation and multi-mover pipelines |
| `tasty6-learner-policy` | `OPERATOR_TOOL` | Manual promotion/review workflow; pinned release |
| `tasty6-learning-compiler` | `ACTIVE_RUNTIME` | Read-only market-session post-processing |
| `tasty6-live-gateway` | `OPERATOR_TOOL` | Manual live-position refresh and startup/preflight checks |
| `tasty6-movers` | `OPERATOR_TOOL` | Simulation, qualification, and mover workflows |
| `tasty6-option-model` | `OPERATOR_TOOL` | Complete simulation pipeline and readiness checks |
| `tasty6-positions` | `OPERATOR_TOOL` | Simulation pipeline and position-management runbook |
| `tasty6-predict` | `OPERATOR_TOOL` | Simulation, prediction, and model-test workflows |
| `tasty6-projection-server` | `ACTIVE_RUNTIME` | `tasty6-projection.service` |
| `tasty6-qualify` | `UNREFERENCED_CANDIDATE` | No service, script, README, or runbook reference found |
| `tasty6-raw-summary` | `OPERATOR_TOOL` | Raw-recording diagnostic documented in build status |
| `tasty6-recorder` | `ACTIVE_RUNTIME` | Read-only market and volatility-shadow services |
| `tasty6-registry` | `UNREFERENCED_CANDIDATE` | No service, script, README, or runbook reference found |
| `tasty6-replay` | `OPERATOR_TOOL` | Qualification, simulation, and replay workflows |
| `tasty6-research` | `OPERATOR_TOOL` | Complete simulation pipeline |
| `tasty6-research-project` | `OPERATOR_TOOL` | Complete simulation pipeline |
| `tasty6-sensor-replay` | `UNREFERENCED_CANDIDATE` | No service, script, README, or runbook reference found |
| `tasty6-session-audit` | `TEST_ONLY` | Build 1 qualification and readiness workflows |
| `tasty6-session-engine` | `ACTIVE_RUNTIME` | Read-only market-session service; pinned release |
| `tasty6-shadow-gate` | `UNREFERENCED_CANDIDATE` | No service, script, README, or runbook reference found |
| `tasty6-sim-exchange` | `OPERATOR_TOOL` | Complete and live simulation workflows |
| `tasty6-storage-controller` | `ACTIVE_RUNTIME` | Read-only market-session storage policy |
| `tasty6-trade-qualification-sidecar` | `ACTIVE_RUNTIME` | Read-only market-session workflow |
| `tasty6-twin-analyze` | `UNREFERENCED_CANDIDATE` | No service, script, README, or runbook reference found |
| `tasty6-validate` | `TEST_ONLY` | Build validation workflow |
| `tasty6-variance-sim` | `TEST_ONLY` | Protected volatility/variance research workflow |
| `tasty6-volatility` | `ACTIVE_RUNTIME` | Protected volatility-shadow service and manual shadow workflow |
| `tasty6-volatility-journal` | `ACTIVE_RUNTIME` | Protected volatility-shadow service and manual shadow workflow |
| `tasty6-volatility-qualify` | `TEST_ONLY` | Protected volatility qualification workflow |
| `tasty6-wave` | `OPERATOR_TOOL` | Wave evaluation runbook |
| `tasty6-wave-research` | `OPERATOR_TOOL` | Wave research runbook |
| `tasty6-wave-research-agents` | `OPERATOR_TOOL` | Wave post-session research runbook |
| `tasty6-wave-tactical` | `OPERATOR_TOOL` | Wave tactical-assessment runbook |

Before retiring any `UNREFERENCED_CANDIDATE`, identify shell-history/manual use and name an owner.
The protected volatility binaries are not retirement candidates while that program is active.

## Service ownership

| Service | Classification | Executable dependency chain |
|---|---|---|
| `tasty6-market-session.service` | `ACTIVE_RUNTIME` | `sim-morning-readiness.sh` then `run-read-only-market-session.sh`; requires recorder, forecast sidecar, session engine, trade-qualification sidecar, journal, learning compiler, compatibility qualifier, and storage controller |
| `tasty6-projection.service` | `ACTIVE_RUNTIME` | `tasty6-projection-server`; seeds the runtime directory from tracked `ui/public/replay-view.json` |
| `tasty6-qualified-pipeline@.service` | `OPERATOR_TOOL` | `run-qualified-complete-pipeline.sh` then the complete simulation pipeline |
| `tasty6-ui.service` | `ACTIVE_RUNTIME` | `npm run dev`; depends on the projection service |
| `tasty6-volatility-shadow.service` | `ACTIVE_RUNTIME` | `run-live-volatility-shadow.sh`; requires recorder, volatility journal adapter, and volatility engine |

## Direct Rust dependencies

This is the post-cleanup direct-dependency surface. Optional dependencies are marked `(optional)`.

| Package | Direct dependencies |
|---|---|
| `tasty6-core` | chrono, hex, serde, serde_json, sha2, thiserror, uuid |
| `tasty6-control` | chrono, serde, serde_json, sha2, thiserror |
| `tasty6-journal` | base64, chrono, hex, rusqlite, serde, serde_json, sha2, tasty6-core, thiserror, zstd |
| `tasty6-market` | base64, chrono, futures-util, hex, tasty6-journal, reqwest, secrecy, secret-service, serde, serde_json, sha2, tasty6-core, tasty6-platform, thiserror, tokio, tokio-tungstenite |
| `tasty6-movers` | chrono, hex, serde, serde_json, sha2, tasty6-core, tasty6-replay, thiserror |
| `tasty6-options` | chrono, serde, serde_json, tasty6-core, thiserror |
| `tasty6-platform` | chrono, hex, pollster (optional), serde, serde_json, sha2, tasty6-core, thiserror, wgpu (optional) |
| `tasty6-positions` | chrono, serde, tasty6-core, tasty6-options, tasty6-simulation, thiserror |
| `tasty6-prediction` | chrono, hex, serde, serde_json, sha2, tasty6-core, thiserror |
| `tasty6-replay` | chrono, hex, tasty6-journal, serde, serde_json, sha2, tasty6-core, tasty6-market, thiserror |
| `tasty6-simulation` | chrono, serde, tasty6-core, tasty6-options, thiserror |
| `tasty6-structure` | chrono, serde, tasty6-core, tasty6-volatility, thiserror |
| `tasty6-tastycast` | chrono, hex, serde, serde_json, sha2, tasty6-core, tasty6-prediction, thiserror |
| `tasty6-variance` | chrono, serde, tasty6-core, tasty6-options, tasty6-structure, tasty6-volatility, thiserror |
| `tasty6-volatility` | chrono, serde, tasty6-core, thiserror |
| `tasty6-wave` | chrono, serde, serde_json, sha2, tasty6-core, thiserror |
| `tasty6-candidates` | anyhow, clap, serde, serde_json, tasty6-options, tasty6-simulation, tasty6-journal, tasty6-core |
| `tasty6-forecast-sidecar` | anyhow, chrono, clap, hex, serde, serde_json, sha2, tasty6-core, tasty6-platform, tasty6-tastycast, tasty6-prediction, tasty6-journal, tokio |
| `tasty6-journal-cli` | anyhow, chrono, clap, serde_json, tasty6-journal |
| `tasty6-label` | anyhow, chrono, clap, serde, serde_json, tasty6-journal, tasty6-core, tasty6-prediction |
| `tasty6-movers-app` | anyhow, chrono, clap, tasty6-journal, serde, serde_json, sha2, tasty6-core, tasty6-movers, tasty6-replay |
| `tasty6-ops` | anyhow, axum, base64, serde_cbor, chrono, clap, futures-util, hex, rayon, serde, serde_json, sha2, rusqlite, uuid, zstd, tasty6-core, tasty6-control, tasty6-platform, tasty6-market, tasty6-movers, tasty6-options, tasty6-prediction, tasty6-positions, tasty6-replay, tasty6-simulation, tasty6-tastycast, tasty6-wave, tasty6-journal, tokio |
| `tasty6-option-model` | anyhow, chrono, clap, tasty6-journal, serde, serde_json, tasty6-core, tasty6-options, tasty6-prediction |
| `tasty6-positions-app` | anyhow, chrono, clap, serde, serde_json, sha2, tasty6-journal, tasty6-core, tasty6-positions, tasty6-options, tasty6-simulation |
| `tasty6-predict` | anyhow, chrono, clap, tasty6-journal, serde, serde_json, sha2, tasty6-core, tasty6-movers, tasty6-prediction, tasty6-replay |
| `tasty6-recorder` | anyhow, chrono, clap, tasty6-journal, serde, serde_json, tokio, tasty6-core, tasty6-market, tasty6-movers, tasty6-replay |
| `tasty6-replay-app` | anyhow, chrono, clap, tasty6-journal, serde_json, tasty6-core, tasty6-replay, tasty6-positions, tasty6-options |
| `tasty6-sim-exchange-app` | anyhow, chrono, clap, tasty6-journal, serde, serde_json, sha2, tasty6-core, tasty6-simulation |
| `tasty6-validate` | anyhow, chrono, clap, serde_json, tasty6-core |
| `tasty6-volatility-app` | anyhow, chrono, clap, tasty6-journal, serde, serde_json, tasty6-core, tasty6-options, tasty6-positions, tasty6-structure, tasty6-variance, tasty6-volatility |
| `tasty6-wave-app` | anyhow, chrono, clap, reqwest, serde, serde_json, tasty6-core, tasty6-wave |

Seven unused direct dependencies were removed after an all-target/all-feature package check:

- `chrono` and `sha2` from `tasty6-candidates`
- `sha2` from `tasty6-label`
- `sha2` from `tasty6-option-model`
- `tokio` from `tasty6-replay-app`
- `hex` from `tasty6-sim-exchange-app`
- `uuid` from `tasty6-journal`

## UI reachability and generated assets

The production root is `ui/src/main.tsx` -> `app/App.tsx`. Every component under
`ui/src/components` is reachable from that root, directly or through another component. The
adapter, animation, chart, contract-pair, scan-state, and primary view-domain modules are also
reachable. TypeScript's unused-local and unused-parameter checks pass.

Two exports exist only to make production logic directly testable: `defaultStrategyKey` and
`LIVE_ARM_CONFIRMATION`. They are `TEST_ONLY` exports of otherwise active modules and should stay.

`ui/src/domain/tastycastV4.ts` is an `UNREFERENCED_CANDIDATE` at the bundle level. It is explicitly
documented as a research contract not required by the current production UI, so it remains tracked
until the TastyCast v4 owner decides whether it is the canonical cross-language schema or obsolete.

| Path | Size at audit | Classification | Rule |
|---|---:|---|---|
| `target/` | 11 GiB | `GENERATED_REBUILDABLE` | May be cleared for disk pressure; expect slower rebuilds |
| `ui/dist/` | 688 KiB | `GENERATED_REBUILDABLE` | Recreated by `npm run build` |
| `ui/public/views/` | 90 MiB | `GENERATED_REBUILDABLE` | Development/replay projections; excluded from production builds |
| `ui/public/active-views.json` | variable | `GENERATED_REBUILDABLE` | Runtime projection index; excluded from production builds |
| `ui/public/replay-view.json` | tracked | `DURABLE_EVIDENCE` | Compatibility seed copied by the projection service and production build |
| `data/live-read-only/` | 0 bytes after purge | `DEPRECATED` | Live sessions moved to bounded tmpfs and are deleted after online learning |
| `data/operations/` | 1.2 MiB after purge | `ACTIVE_RUNTIME` | Compact inbox, summaries, and safety state only |
| `data/learning/` | 6.3 MiB after purge | `ACTIVE_RUNTIME` | Bounded calibration, policy/skill artifacts, and daily summaries; no example database |
| other `data/` trees | about 2.3 MiB after purge | `DURABLE_EVIDENCE` | Qualification metadata and deliberately small compatibility evidence |

The 2026-09-30 post-learning purge removed the former session recordings, replay copies, smoke
evidence, UI history, and 1.98 GB example database. Persistent `data/` is now about 9.6 MB. The
deleted material is not recoverable from this workspace; compact learned state and safety evidence
were retained.

The production build runs `ui/scripts/verify-production-bundle.mjs`. It fails if `dist/views/` or
`dist/active-views.json` returns and requires the tracked replay compatibility seed.

## Compatibility retention register

The following readers and names constrain future cleanup and refactoring:

| Surface | Classification | Required compatibility |
|---|---|---|
| `.t6j` framing | `DURABLE_EVIDENCE` | Journal format version 1 and record schema 1 in `journal/src/frame.rs` |
| Canonical event envelope | `DURABLE_EVIDENCE` | Schema version 1 in `core/src/event.rs`; retained event IDs, timestamps, origins, and payloads |
| Market/replay events | `DURABLE_EVIDENCE` | `MARKET_QUOTE`, `MARKET_TRADE`, `MARKET_GREEKS`, `MARKET_SUMMARY`, `MARKET_STREAM_HEALTH`, `EQUITY_SESSION_STATE`, `UNDERLYING_TRADING_METADATA`, `UNDERLYING_QUOTE_SNAPSHOT`, `MOVER_UNIVERSE_SELECTED`, and `BOUNDED_OPTION_CHAIN_SELECTED` |
| Recorder reference events | `DURABLE_EVIDENCE` | `OPTION_SUBSCRIPTION_CHANGED`, `MARKET_INTEGRITY_SUMMARY`, and existing raw provider event mappings |
| Derived lineage | `DURABLE_EVIDENCE` | Existing mover, prediction, TastyCast, candidate, decision, order, fill, position, and research event names consumed by replay/session projection |
| Research trade archive | `DURABLE_EVIDENCE` | Read schemas 1, 2, and 3; write current schema 3 |
| Warm checkpoint | `GENERATED_REBUILDABLE` | Schema 1; safe to recreate only when the source journal remains intact |
| Fast magazine evidence | `DURABLE_EVIDENCE` | Schema 1 compressed/uncompressed decoding while retained sessions reference it |
| Replay/authoritative view JSON | `DURABLE_EVIDENCE` | Preserve fields needed by recorded views, UI adapters, and projection-server clients |

Any engine extraction must preserve serialized structures, event strings, replay order, rejection
reasons, and decision/order/position lineage. Compatibility removal requires a migration or a
documented retention horizon; a successful compile alone is not proof that old evidence remains
readable.

## Protected worktree scope

The current uncommitted volatility, variance, structure, control, and fly-by-wire changes are
`ACTIVE_RUNTIME` or active development. Cleanup must not edit, move, format, or delete them. Current
session evidence and generated views must not be rewritten as part of source cleanup. The session
engine is 17,982 lines at this audit; decomposition should begin only in extraction-only changes
after the current volatile work is isolated and replay-equivalence fixtures are in place.
