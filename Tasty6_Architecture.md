# Tasty 6 — Implemented Architecture and Operational Truth

**Document type:** as-built architecture, data-flow, safety, and readiness specification  
**Repository:** [`Smccann01/Tasty6`](https://github.com/Smccann01/Tasty6)<br>
**As-of date:** 2026-09-30<br>
**Last architecture review:** 2026-09-30 America/Chicago<br>
**System version:** 31-package Cargo workspace `0.1.0`, Rust 1.94 / edition 2024; React 19.3, TypeScript 5.9, Vite 8.3

This document describes the application that is actually present in this repository. It distinguishes **implemented**, **qualified**, **available but not enabled**, **not integrated**, and **not implemented** behavior. Those states are not interchangeable.

Tasty 6 is a local-first, two-clock options research and simulation cockpit. The ordinary operating
path consumes bounded market truth in RAM, learns from matured outcomes as they arrive, and
discards the transient observations instead of accumulating a market recording. Explicit capture
and replay remain available for selected engineering and qualification campaigns. The system
identifies movers, serves causal TastyCast forecasts, builds volatility and structural evidence,
continuously prebuilds the Wave Trader's directional SIM magazine, simulates execution and position
management, and publishes a read-only cockpit. Live trading is a narrow, physically separated
privilege layered above that evidence. It is not the default operating mode.

The primary code map is [`Cargo.toml`](Cargo.toml). Current operational evidence is summarized in [`docs/build-status.md`](docs/build-status.md), storage behavior in [`docs/storage-policy.md`](docs/storage-policy.md), and mover/position behavior in [`docs/daily-tracking-and-positions.md`](docs/daily-tracking-and-positions.md).

---

## 1. Mission and boundaries

Tasty 6 is a **prediction and options research system**, not a promise of profitable trading. Its job is to produce causal, attributable evidence:

1. Observe a bounded, liquid equity universe.
2. Select the strongest ten session gainers and ten session decliners for detailed work.
3. Declare every configured symbol × decision frame × horizon × model outcome.
4. Keep TastyCast running as the served forecast control while a separate warm worker continuously
   prepares both directional Wave shelves before ignition.
5. Apply causal forecast acceptance to the forecast-led lane. In the fast Wave SIM lane, ordinary
   abstention does not block a breakout ticket; only missing data or strong cached directional
   opposition vetoes it.
6. Name forecast-led families through `structureAdvice`, while the Wave magazine independently
   evaluates its bounded four-family set against explicit direction-conditioned SIM scenarios.
7. Evaluate single-option evidence and two-leg, defined-risk vertical spreads after modeled costs
   only for an accepted parent forecast, except explicitly labeled research-control populations.
8. Simulate conservative execution and deterministic exits.
9. Account for rejected, abstained, expired, unfilled, and losing observations before reducing them
   into bounded sufficient state and discarding routine raw examples.
10. Promote nothing unless frozen validation evidence satisfies a predetermined policy.
11. Keep broker-write authority outside replay, research, simulation, shadow, Wave, OpenAI, and the
    browser.

### 1.1 Master System Architecture: the five-layer stack

The stack is a responsibility and authority model, not a claim that every target data source or
model has been promoted. Each layer may reduce authority; no layer may manufacture evidence or
increase the authority it receives.

| Layer | As-built responsibility | Current boundary |
|---|---|---|
| **1. Ingest Engine** | Consumes tastytrade REST and DXLink market data, normalizes quotes/trades/Greeks/summaries, ranks movers, hydrates a bounded option roster, and publishes freshness/volume counters. | Normal sessions keep no raw payload journal. The normalized inter-process bus is capped at 1 GiB and exists only in tmpfs. Direct OPRA multicast, exchange ITCH, and PCAP feeds are future adapters, not current sources. Borrow, dividend, and corporate-action coverage remains limited to the broker/reference inputs actually present. |
| **2. Surface Engine** | Performs Black-76 inversion, put/call-parity forward estimation, deterministic raw-SVI fitting, residual and butterfly/calendar diagnostics, causal expected realized variance, volatility-of-volatility, jump/hedge penalties, and `VRP*`. | `RESEARCH_MODEL_ONLY_NO_EXECUTION_AUTHORITY`. Continuous multi-expiry evidence is a separate RAM-first shadow service. Raw SVI is implemented; SSVI and a qualified production surface are not. |
| **3. Signal & Portfolio Engine** | Runs TastyCast and Wave, combines `VRP*` with OI-conditioned gamma/vanna/charm structure, evaluates strategy-local permission, constructs defined-risk candidates, and enforces portfolio limits. It also owns paired primary/mirror motion exploration. | Directional SIM and variance research remain distinct. Learned estimates rank exploration but do not remove hard quote, freshness, construction, risk, or authority checks. No model is validated for live promotion. |
| **4. Execution & Hedge Router** | Runs conservative atomic multi-leg SIM orders, position lifecycle, one-shot close-before-reverse protection, and dynamic delta-band research using vanna/charm-aware shadow hedge intents. | The normal path is simulated. Hedge intent and futures fill logic are shadow-only and have no order capability. The broker gateway remains a separate inactive process. |
| **5. Risk, Attribution & Kill Module** | Reconciles factor/P&L attribution, supervises fly-by-wire safety and mission modes, enforces freshness/backpressure/session-loss interlocks, latches variance breakers, and keeps the final live ARM/gate boundary isolated. | `ADVISORY` or `BOUNDED_SIM` only in the integrated session. It cannot weaken compiled risk limits, clear a latched breaker, self-promote research, or acquire broker-write capability. |

```text
read-only market stream
        │
        ▼
1 Ingest ──► bounded normalized bus in tmpfs
        │
        ▼
2 Surface ──► IV/SVI residuals + expected RV/VoV + VRP*
        │
        ▼
3 Signal & Portfolio ──► candidates + primary/mirror experiments
        │
        ▼
4 SIM Execution & Shadow Hedge ──► fills + marks + fixed-horizon outcomes
        │
        ▼
5 Risk/Attribution/Kill ──► permit, degrade, halt, reconcile
        │
        ├──► bounded in-memory live state ──► read-only UI
        └──► compact learner/checkpoint + safety ledger at clean shutdown
```

The fast learning loop compares the exact candidate with a reversed-leg mirror on the same market
vintage. Both one-lot arms use a shared 180-second exit, with paired observations at 15, 30, 60,
and 180 seconds. Results update bounded global, structure, context, and symbol cells in RAM.
Evidence-weighted exploration prefers untested or stronger cells while continuing to sample;
individual outcomes are immediately discarded. Incomplete one-sided fills are censored rather than
mislabelled. Only the bounded research-only aggregate policy is eligible to cross a clean restart.

The intended relationship is:

```text
Broad market discovery and complete prediction stream
                         │
                         ▼
              full simulation population
                         │
                         ├──────────────► research and validation
                         │
                         ▼
              narrow validated live slice
                         │
               gate + risk + health
                         │
              human ARM + final ticket
                         │
               isolated broker adapter
```

Simulation never narrows itself to the live selection. A rejected live candidate remains a research observation and counterfactual. Conversely, a simulation result never becomes broker authority merely because it exists.

---

## 2. Current state at a glance

### 2.1 Status language used by this document

The architecture deliberately separates four states:

| State | Meaning |
|---|---|
| **Implemented** | Code and local tests exist for the behavior. This alone does not prove it on a complete market session. |
| **Exercised** | The behavior has run against retained real-market-derived or controlled fixture evidence. |
| **Qualified** | A retained acceptance artifact records a passing, reproducible gate for the stated scope. |
| **Operationally active** | A process is running now and serving or consuming the named authority. This is transient and does not imply qualification. |

“Builds 0–16 are implemented” therefore does **not** mean every build is market-qualified, profitable, live-enabled, or running as one integrated daemon.

This architecture uses three independent truth sources:

1. repository code and configuration describe what can be started;
2. retained checksummed artifacts describe what has actually been exercised or qualified; and
3. per-user service state, listening sockets, health responses, and the currently published JSON describe what is running and visible now.

If those sources differ, the narrower claim wins. A type or CLI is not an operational service; a running transport is not a running prediction engine; and a replay projection is not a live market connection.

### 2.2 Runtime truth contract

Runtime state is intentionally not frozen into this repository document. Service activity,
published projections, market phase, and source freshness change independently of the checked-in
code. The authoritative workstation check is:

```bash
./scripts/sim-morning-readiness.sh --infrastructure-only
./scripts/sim-morning-readiness.sh --strict
./scripts/market-session-status.sh
```

| Runtime question | Authoritative source | What it proves |
|---|---|---|
| Are the UI and projection transports running? | user-service state, loopback sockets, and health endpoints | Transport availability only. |
| Is current market evidence connected and fresh? | projection `operatingContext`, provenance, and availability fields | Read-only data authority for that projection. |
| Is the closed-loop simulator attached? | exact `ACTIVE_SIMULATION_EXECUTION` availability | Selector, simulated exchange, and position manager are connected; it does not prove edge. |
| Is TastyCast attached? | symbol-local `tastycast`, acceptance, and structure-advice lineage | A causal served forecast exists for that decision vintage. |
| Is the V4 Forecast Center attached? | `v4ForecastCenter` with research-only authority | A0–A5 research evidence is visible; pruning and promotion remain unavailable. |
| Is Wave attached? | `waveTrader` with matching symbol/time lineage and SIM-research authority | Valid Wave evidence is visible; this alone cannot select or manage a trade. |
| Can the broker be written? | isolated gateway state plus a current gate decision, fingerprint, and ARM lease | Only the exact bound order may proceed. The normal projection path always reports `NONE`. |

[`ui/public/replay-view.json`](ui/public/replay-view.json) is an explicit replay compatibility seed,
not the normal live transport. During a scheduled session the projection server requires the
in-memory owner and private socket stream. Any explicitly staged file must still satisfy the full
runtime contract and embedded `STALE`, `DISCONNECTED`, or simulation-paused state always wins over
its filename or the health of the web server.

Repository binaries do not retroactively change a running process or an already-published
projection. Operational claims must name the process run, source session, configuration hash, and
projection generation being observed. When code, retained evidence, and current runtime state
differ, the narrower authority always wins.

### 2.3 Capability and qualification matrix

| Area | Implementation state | Evidence/qualification state | Operating boundary |
|---|---|---|---|
| Event, identity, configuration, authority, permission, and lifecycle contracts | Implemented and tested | Workspace test coverage | Used throughout all artifacts |
| RAM-first live state and retention | Implemented: tmpfs session root, raw suppression, in-memory SQLite projection owner, Unix-socket fan-out, online learning, compact shutdown persistence, exact transient deletion | 90-second canary retained no raw/forecast journals, peaked below 3 MiB transient state, and retained only a small fly-by-wire ledger | Required by the scheduled session; 1 GiB transient cap; persistent offline database budget is zero |
| Fly-by-wire supervision | Implemented as `TASTY6_FLY_BY_WIRE_V1`: advisory/bounded-SIM authority, safety and mission state, reviewed profiles, confirmation/dwell rules, hard interlocks, and audited operator transitions | Deterministic control and UI contract tests | Cannot weaken compiled limits, clear a latched breaker, or acquire broker-write authority |
| Paired motion learning | Implemented as `TASTY6_FAST_HIERARCHICAL_MIRROR_EXPLORATION_V2_RAM_ONLY`: exact reversed-leg pairs, shared 180-second exit, 15/30/60/180-second checkpoints, four-level bounded aggregation, and evidence-weighted exploration | Focused engine tests cover mirror construction, fixed horizon, paired loss accounting, and aggregate restoration | SIM research only; maximum 128 open/pending arms; raw outcomes retained: zero |
| Volatility, structure, and variance stack | Black-76 inversion, parity forwards, raw SVI, residual/arbitrage diagnostics, RV/VoV/VRP*, OI-conditioned Greeks, strategy-local permission, shadow hedge, attribution, and breakers implemented | Deterministic tests and continuous shadow plumbing; no independent real-data campaign has passed | Research/shadow or bounded SIM review only; no direct broker execution authority |
| Read-only tastytrade REST/DXLink acquisition and normalization | Implemented | One full SPY session marked PASS | Stopped between sessions; scheduled runner starts it at 08:15 |
| Raw replay | Implemented | Repeatability marker PASS | Available by CLI, not running continuously |
| Normalized replay | Implemented | Equivalent/repeatable marker PASS | Available by CLI, not running continuously |
| Journal, manifests, archives, bounded readers, session storage report | Implemented and tested | Large-file bounded-memory measurements and migration report retained | Normal operation uses a tmpfs normalized bus and deletes it after verification; durable manifests/archives are explicit replay tooling |
| Bounded offline learning store | Implemented: compressed forecast/outcome joins, completed-trade and counterfactual examples, skill maps, V4 evidence, and seven trade-specific shadow learners | Schema 10 bounds every staged population and preserves missing-field coverage; historical examples were purged after compact state extraction | Disabled in normal operation (`learning_database_bytes: 0`). An operator may stage it for an offline campaign; its reports remain shadow-only and require later human-reviewed activation |
| Mover ranking and daily 10-up/10-down roster | Implemented and replay-exercised | Raw/normalized mover equivalence PASS | Stopped between sessions; complete-session rotation qualification remains open |
| Dynamic focused-option subscription state machine | Implemented and connected in-process to `DailyMoverTracker` | Unit/protocol tests, closed-market connectivity smoke, and current regular-hours admissions/hydration exercised | Available in the recorder but disabled in the scheduled SPY canary; end-of-session rotation/reconnect/replay qualification is still open |
| Prediction dispositions and baseline forecasts | Implemented and replay-exercised | Stream completeness demonstrated on retained runs | Published predictions are explicitly unvalidated |
| `TastyCast` causal ensemble sidecar | V1 ensemble, V2.0 bounded adaptive conformal intervals, V2.1 causal cross-market features, V3.0 analytical first-passage surfaces, a V3.1 empirical discrete-hazard challenger, V3.2–V3.7 shadow attachments, and V4.0 `ModelForecast`/`ServedForecast` research contracts are implemented and tested | The served ensemble is eight Active members including `GRADIENT_BOOSTED` (`TASTYCAST_CAUSAL_STUMP_BOOST_V1`) and `TEMPORAL` (`TASTYCAST_CAUSAL_HOLT_TEMPORAL_V1`). The analytical control publishes a 30s–30m barrier grid; prior-day challenger evidence is attached and interpolated to real strikes as `SHADOW_ONLY_UNCALIBRATED`. V4 dual-writes lineage-complete control forecasts beside that served artifact. | Challengers and V4 contracts have no pruning, ensemble-weight, SIM-selection, promotion, or broker authority. Foundation is a V4 research family, not a served ensemble member. |
| V4 Forecast Center (A0–A5) | Implemented: session engine `attach_v4_forecast_center`, UI `ForecastCenter` / Models tab, adapter fail-closed on pruning or LIVE | Unit tests reject `pruningAuthorized=true` and require `RESEARCH_ONLY_NO_PROMOTION_AUTHORITY` | Attached only when matching artifacts exist. Otherwise the UI shows a missing-center state. It cannot prune, rank SIM, or authorize LIVE. |
| Wave Trader deterministic challenger | Implemented as the `wave` domain crate and `tasty6-wave` JSONL/research applications: SCAN → DETECT → FOCUS → ATTACK → MANAGE → LEARN, plus a prebuilt-magazine fast-entry slice | Domain and session-engine tests cover freshness, trigger persistence/release, fire gates, immutable lineage, unchanged consider/risk recheck, WaveId attachment, and the 600-second ceiling; representative identical-tape M18 qualification has not been completed | Published authority is SIM/research only. Fast timing requires a separately version-bound activation; an older Wave activation cannot authorize it. |
| Wave learning, acceleration, and OpenAI research | Horizon/factor residuals, chronological logistic and GBDT controls, strict holdouts, equivalent-output accelerator selection, tactical read-only tools, post-session analysts, and deterministic ignition/entry/structure/execution/management/gate/reliability trade learners are implemented. The cockpit exposes the learner funnel and active reviewed rules | Every learner reports sample/day sufficiency, missing-field coverage, recommendations, and walk-forward results. Recommendations require five prior training days plus five out-of-sample days, minimum samples, positive lower-95% improvement, and bounded day concentration. Current evidence has no automatically active recommendation | Learners never self-promote. `tasty6-learner-policy` requires an explicit reviewer and audit reason. V1 activation can only block a chronologically qualified harmful structure in SIM at warm selection and final fire recheck; positive preference, gate relaxation, exit changes, risk changes, and LIVE remain outside its authority. CPU remains authority; OpenAI has no policy, promotion, risk, execution, or broker tools. |
| Delayed outcomes and forecast metrics | Terminal scores plus realized path volatility, upside/downside excursion, forecast-aligned MFE/MAE, source-cross pattern, interquartile touch/first-touch, terminal direction, every standardized barrier touch, and first-touch time are implemented | Unit-tested with bounded barrier examples and skill-map compilation; representative longitudinal evidence remains incomplete | No qualified multi-regime barrier calibration or learned first-passage promotion claim. |
| Immutable `ScenarioSet` and option repricing | Implemented, tested, and connected to the live read-only session engine | Fresh real quote/Greek frames have produced lineage-consistent contract projections for admitted movers; SPY remains blocked when Greeks are stale | Selected admitted movers publish authoritative `SCENARIO_EVALUATED_UNCALIBRATED` contracts; stale symbols remain reference-only |
| Forecast acceptance and archetype | Implemented and tested as `TASTYCAST_FORECAST_ACCEPTANCE_V1`; it uses only causal underlying-forecast evidence and cannot inspect option economics | Unit and UI contract tests cover accepted/abstained decisions, score integrity, lineage, and fail-closed legacy payloads | Runs only on current causal forecast evidence; abstention closes new expression/SIM entry while preserving research and existing-position management. |
| Forecast structure advice | Implemented as `TASTYCAST_STRUCTURE_ADVICE_V3_MAGAZINE_STAGING` in [`tastycast/src/structure_advice.rs`](tastycast/src/structure_advice.rs); session engine attaches `structureAdvice` after TastyCast and V4 | Unit tests cover abstain → `NONE`, accepted forecast + idle Run → direction-aligned credit-first staging with a debit alternate, and V4 notes that cannot change `advisedKind`. Adapter rejects a tradable kind while `EXPRESSIONS_CLOSED`. | Authority is `SHADOW_STRUCTURE_ADVICE_NO_EXECUTION_AUTHORITY`. It names a pre-ignition family; it cannot prune, authorize LIVE, or bypass `consider()`/fire/risk gates. |
| Forecast compatibility filter | Independently versioned SHADOW, SOFT, and HARD policies plus bounded journaling, learning, calibration, qualification, and expiring activation artifacts are implemented for long contracts and all four vertical families | Unit, producer, compiler, qualifier, adapter, and UI tests cover debit/credit objectives, uncertainty bounds, missing evidence, lineage, counts, and stale activation | Current mode remains SHADOW until the five-day SOFT qualification passes. SOFT affects SIM eligibility only; HARD requires a separate twenty-day SOFT campaign and prunes qualified spreads only. No broker-write authority is granted. |
| Trade qualification sidecar | A deterministic SHADOW policy verifies forecast direction, frozen-ScenarioSet economics, net leg Greeks, stressed execution cost, freshness, liquidity, and forecast compatibility for every expression. The independent sidecar reproduces engine decisions and retains only bounded latest state. | Policy tests, engine compile, UI validation, and mismatch detection are implemented; chronological outcome qualification has not started | Results are `SHADOW_ONLY_UNVALIDATED` and cannot filter SIM orders until a separate promotion campaign proves improved after-cost outcomes. |
| Four defined-risk vertical families, evaluation, Pareto/rank views | Implemented and tested; live vertical generation/evaluation is attached to the same ScenarioSet as single contracts and is now gated by forecast acceptance | Live UI audit exercised all four vertical families plus long calls/puts before the new gate; Spread Lab component tests pass with published evidence and fail closed with none | New operating expressions/spreads require an accepted forecast. The Spread Lab is a viewer of published two-leg evaluations, not a browser-side optimizer. Missing current evidence produces zero structures. |
| Simulated exchange | Implemented, replay-exercised, and attached to the continuous session engine | Reconstructable retained fills plus regular-hours closed-loop fills/expiry; full-day qualification pending | Paused between sessions; no broker submissions |
| Position manager | Implemented, recovered, replayed, soaked, and attached to continuous SIM fills; updates carry exact policy and a bounded five-second maturity trail | 500-position controlled soak, retained replay evidence, and regular-hours position lifecycle exercised; full-day qualification pending | Historical rows remain visible; management is paused while source data is stale |
| Candidate ledger and research reports | Implemented and exercised | Retained result is negative after costs | No evidence has earned promotion |
| Validated setup registry and promotion policy | Implemented and tested | No active validated setup exists | Registry provides no deployment authority |
| Shadow gate, health/risk checks, live twin, automation approval | Implemented as tools | No qualifying shadow campaign | Cannot promote without an active setup |
| ARM lease, broker reconciliation, atomic two-leg order checks | Implemented and safety-tested | Read-only production reconciliation previously exercised; no submission acceptance | Not exposed by the default read-only UI path. The ARM service and broker-write gateway must be started separately. |
| React operating UI | Implemented, tested, and built: Wave Chart V2 as the primary live chart, one-click Option/Research chart modes, ticker search, Models and Wave tabs, structure-advice rail, strategy-family comparison, Spread Lab, open-trade maturity, research, and Operations | Runtime adapter fails closed; same-origin projections only; component and browser suites cover the four Wave horizons, observed-only volume, barrier/peak/attack rendering, legacy option dual-path, Wave authority, and Spread Lab | Available on loopback when its service is active. Wave defaults to 5m; 15m/30m are labeled context-only and never extend the 600-second hold ceiling. Search pins allowlisted tickers and may fall back to recorded `/views/<SYMBOL>.json`. Hidden dock tabs stay in the DOM; chart paths are downsampled; dock updates may defer behind the live chart. |
| Read-only projection server and context enforcement | Implemented and tested | 250 ms stream/health smoke and UI browser suite pass | When active, rejects context requests not echoed by the projection; it cannot activate LIVE or manufacture latency. |
| Continuous read-only/SIM session engine | Implemented as `tasty6-session-engine`; tails a growing normalized tmpfs bus, rebuilds bounded snapshots, evaluates fresh options/spreads, runs selective portfolio SIM plus paired motion experiments, and publishes to in-memory live state | Component/replay evidence passes; complete regular-session closed-loop qualification remains pending | Publishes `ACTIVE_SIMULATION_EXECUTION` only when the full SIM loop is attached; broker-write remains `NONE` |
| Performance telemetry and warm recovery | Bounded stage histograms, RSS/thread/counter gauges, exact-offset compact checkpoint restore, projection dedupe, and cached contract-scenario batch evaluation are implemented and tested | Retained 32,939-record cold/warm smoke restored byte offset 56,009,101 with zero historical records reread; complete-session and maximum-load qualification remain pending | Telemetry cannot grant market, model, SIM, or broker authority. |
| Authoritative mode controller | Not implemented end to end | None | Context requests remain fail-closed; the session engine publishes PROD/SIM/read-only authority only |
| Opportunistic GPU accelerator | Implemented as `platform::accelerator`: CPU is `AUTHORITY`; Vulkan/`wgpu` is an optional `RESEARCH_ACCELERATOR` after a 1.5× benchmark win. ROCm/CUDA are enum slots only. | Unit tests cover CPU-only probe, skip, faster-GPU enable, slower-GPU disable, and the no-authority contract. Default workspace builds do not enable `gpu`. | Default operation is `CPU_ONLY`; GPU failure cannot affect journals, SIM, risk, or the served forecast. |

### 2.4 Recorded qualification evidence

The evidence claims below are historical, scope-specific results recorded by the build and
qualification documents. A local clone may compact or remove the bulky source sessions under the
verified storage policy; the claim is valid only when its named checksums and acceptance artifacts
are retained together. These evidence sets answer different questions and must not be conflated:

- The full SPY recording marker verifies capture artifacts and checksums for `session-20260916-SPY`.
- Golden raw and normalized replay markers verify repeatability and equivalence for that session.
- The mover marker verifies raw/normalized ranking equivalence.
- The compact full-stream checkpoint reports 2,805 expected and actual observations, zero missing, reconstructable P&L, and a frozen bundle digest.
- Its research projection contains 21,339 observations. The SIMULATION_SELECTED population has 1,368 observations, 191 completed trades, 191 losses, approximately `-$10.54` expectancy, and approximately `-$2,013.40` total P&L after modeled costs.
- Its option-model report selected twelve SPY contracts but rejected all twelve because quotes were 0–1 seconds old while Greeks were 174–208 seconds old. Status is `BLOCKED_UNTRUSTED_OPTION_INPUTS`.
- A newer storage-report implementation has been smoke-tested against retained artifacts, but the compact checkpoint predates automatic publication and therefore does not contain `session-storage-report.json` itself.
- A 95-second read-only production/overnight smoke of the integrated dynamic recorder captured 416 raw records and 857 normalized events across 45 validated discovery symbols and twelve initial SPY option contracts, with zero malformed frames, crossed quotes, timestamp regressions, stale windows, disconnects, or local gaps. The sample included 688 quotes, 89 trades, 57 summaries, and 12 Greek events. It did not create a qualifying top/bottom roster rotation during the short closed-market interval.
- That smoke's recursive storage report accounts for two source files totaling 28,320,855 bytes: 26,872,480 raw/source-evidence bytes and 1,448,375 normalized/audit-evidence bytes, with zero unclassified bytes. The report file itself is the output of that inventory and is not counted as an input artifact. These numbers qualify the short sample only; they are not a full-session storage estimate.
- The integrated [`run-read-only-market-session.sh`](scripts/run-read-only-market-session.sh) path subsequently passed bounded 60- and 90-second production-data runs. The 90-second run captured 385 raw and 761 normalized records with zero malformed frames, crossed quotes, timestamp regressions, stale windows, disconnects, reconnects, or local sequence gaps. The session engine consumed all 761 normalized records, emitted 972 mover observations, declared 180 prediction dispositions, retained 84 predictions, and published a five-point SPY forecast plus twelve exact option references. Both journals independently verify.
- The 90-second run's recursive report accounts for 30,844,764 bytes: 26,849,255 raw/source-evidence bytes, 1,746,802 audit-evidence bytes, 2,246,600 rebuildable-projection bytes, and 2,107 unclassified log/status bytes. This is closed-market smoke evidence, not a regular-session volume forecast or dynamic-roster qualification.
- After the same-session mover-detail publication correction was replayed, `session-storage-report-current.json` accounts for 33,553,718 bytes across the retained source run and two intentional engine runs: 26,849,255 source, 2,205,242 audit, 4,496,677 rebuildable, and 2,544 unclassified bytes. An obsolete intermediate refresh run was moved to desktop trash rather than retained as duplicate evidence.
- A corrected regular-hours closed-loop smoke reached the live tail without selecting during
  recovery, published 8–60 ScenarioSet-evaluated verticals on fifteen mover views, recorded an
  explicit five-second TIF expiry, and opened two atomic SIM positions. Eighteen coalesced position
  updates occupied 72 KiB. This exercises the integrated handoffs and storage bound; it is not a
  complete-session or profitability qualification.
- A documented real-market-journal TastyCast V2.0 smoke published twelve conformal-aware forecasts
  and eight matured outcomes. The one-minute horizon correctly remained `WARMING 8/30`, the other
  horizons had no matured sample yet, the bounded checkpoint was approximately 2.3 KiB, and
  broker-write capability remained `NONE`.
- A prior unfinished live-session observation exceeded one million consumed source records,
  exposed seventeen focused symbols, and published rich ScenarioSet evidence on fifteen mover
  views while root SPY remained reference-only. Those counters are diagnostic history, not a frozen
  qualification artifact or a statement about the current runtime.

### 2.5 Explicit current limitations

1. Fresh option-model input now produces rich `contracts[]`, `spreads[]`, and strategy opportunities
   on admitted mover views, and retained/current regular-hours evidence proves that bridge. What is
   still absent is a **completed and qualified full session** with freshness coverage reported for
   every focused root and forecast horizon.
2. Daily mover rotation drives raw-first, bounded chain hydration and DXLink add/remove commands
   in-process. Regular-hours admission/hydration is exercised; a completed qualification must still
   cover releases, scheduled refreshes, capacity swaps, reconnect recovery, and replay equivalence.
3. No active calibrated or validated setup exists. The shadow/live gate cannot legitimately promote a candidate.
4. The UI receives changed projections through a read-only 4 Hz coalescing SSE server. The weekday
   producer is timer-managed and is stopped between sessions; it has not yet completed and qualified
   an entire regular session under the new bounded-learning lifecycle.
5. Normal/Extended, SIM/LIVE, and PROD/CERT controls make requests only. They cannot create broker authority, and static replay cannot report real broker latency.
6. The live write code is physically separate and inactive. The running browser has neither credentials nor an order-submission endpoint.
7. The directional option repricer remains a bounded Greek/Taylor approximation. A separate
   research surface engine implements Black-76 inversion and raw-SVI slices, but it is not yet a
   qualified execution input and SSVI is not implemented.
8. The volatility/structure research path now derives point-in-time OI-conditioned gamma, vanna,
   charm, and regime evidence. Dealer sign remains an estimate with explicit confidence; gamma
   flip, max pain, direct dealer inventory, and a qualified full-surface probability-of-touch model
   remain absent from the authoritative trading path.
9. The continuous engine re-evaluates an open position only while an exact same-leg spread remains
   available in a fresh ScenarioSet. It does not extrapolate missing Greeks or silently substitute
   a nearby strike; the last authoritative probability remains timestamped and visible.
10. A weekday 08:15 America/Chicago user timer starts the seven-hour market recorder, TastyCast,
    and the closed-loop SIM session engine. `SIM ENGINE ACTIVE` requires the exact
    `ACTIVE_SIMULATION_EXECUTION` projection state; any missing producer fails closed in the UI and
    strict readiness script.
11. `TastyCast` forecast quality means causal data/model consistency, not profitable edge. The
    served ensemble includes deterministic boosted and temporal members, while V4 challenger
    families remain separately identified research evidence. Interval calibration does not
    calibrate probability-up or trading expectancy.
12. Wave software is integrated, but no representative identical-opportunity M18 campaign has
    qualified it. No governed Wave SIM activation or Wave position-manager promotion is claimed;
    without current matching evidence the UI must show `awaiting causal evidence`.
13. Exact-offset compact warm recovery is implemented and tested, but complete-session restart,
    maximum-load, RSS, storage-slope, and source-to-SSE latency qualification remain open.
14. OpenAI tactical and post-session research paths are shadow-only. Their outputs can annotate
    evidence or propose replay experiments but cannot alter policy, qualify themselves, manage a
    position, or reach broker-write capability.

### 2.6 Current end-to-end boundary

The implemented operating path is a production-market-data, broker-read-only session with an
attached SIM-only execution loop. Wave joins as optional, separately validated challenger evidence;
it does not replace the TastyCast control:

```text
production tastytrade REST + DXLink (read only)
              │
              ▼
normalized growing bus in tmpfs
        ┌──────────────┼────────────────────────┐
        ▼              ▼                        ▼
TastyCast sidecar  continuous session engine  optional Wave path
served control     movers / baseline state    challenger evidence
forecasts/outcomes          │                 latest/<SYMBOL>.json
        └──────────────┬────┴────────────────────┘
                       ▼
         lineage and authority validation
                       │
                       ▼
            frozen ScenarioSets when
          quote + Greek evidence is fresh
                       │
             ┌─────────┴──────────┐
             ▼                    ▼
       contracts/spreads    bounded SIM selector
                                  │
                                  ▼
                         atomic simulated exchange
                                  │
                                  ▼
                      position manager + pin file
             └────────────────────┬───────────────┘
                                  ▼
          CONNECTED / ACTIVE_SIMULATION_EXECUTION
              │
              ▼
bounded live-state ingest/subscribe Unix sockets
(SIM context, broker write NONE)
              │
              ▼
read-only projection server (in-memory Arc snapshot cache; no live file fallback)
              │
              ▼
same-origin SSE through Vite
              │
              ▼
React rendering and cosmetic interpolation
```

The session engine closes the normalized-bus-to-forecast/UI portion in code:

```text
growing normalized tmpfs bus
  → bounded SnapshotBuilder
  → MoverEngine + DailyMoverTracker
  → explicit baseline prediction dispositions + independent TastyCast attachment
  → optional V4 Forecast Center and Wave evidence attachment after strict validation
  → atomic in-memory snapshot publication
  → live-state fan-out and SSE transport
```

The independent [`tastycast`](tastycast/src/lib.rs) library and
[`tasty6-forecast-sidecar`](apps/tasty6-forecast-sidecar/src/main.rs) provide this active,
read-only forecast path:

```text
normalized market bus in tmpfs
  → allowlisted primary + current top/bottom mover focus file
  → one-second bounded price samples (maximum 2,100 per retained symbol)
  → always-retained SPY / QQQ / IWM / DIA / SMH / SOXX context samples
  → 15-second causal decision frame
  → regime classifier
  → prior + momentum + mean reversion + alpha/beta state-space
    + logistic direction + return regression
  → frozen TASTYCAST_REGIME_WEIGHTS_V1 mixture
  → 1m / 5m / 15m / 30m P10/P25/P50/P75/P90 distributions
  → immutable in-memory TASTYCAST_FORECAST event
  → delayed TASTYCAST_FORECAST_OUTCOME terminal + path labels
  → atomic latest state in the transient sidecar directory
  → session-engine projection attachment
  → strict TypeScript runtime validation
  → TastyCast horizon/regime/consensus panel + five-minute chart cone
```

The served control in that diagram remains the V1 ensemble wrapped by the implemented V2 adaptive
conformal interval path. Matured outcomes feed a separately checkpointed calibrator; raw ensemble
quantiles remain in the forecast and the served interval changes only after the horizon-specific
30-sample warm-up. V2.1 binds an immutable `TASTYCAST_CROSS_MARKET_CONTEXT_V1` snapshot to each
forecast. V4 dual-writes lineage-complete A0–A5 model forecasts and can attach prior-day skill and
campaign evidence, but those research contracts do not change the served distribution, weights, or
SIM authority.

The optional Wave path publishes one bounded `WaveEvaluation` per chronological causal frame and,
when a state directory is configured, atomically replaces `latest/<SYMBOL>.json`. The session
engine accepts that evidence only when its symbol, timestamps, identity, authority, and size match
the current projection. A Wave attack must name a candidate already present in the option/spread
population and pass the unchanged `consider()` and risk chain. Without a content-bound activation
earned by an identical-opportunity chronological campaign, the attachment is UI/shadow evidence
only. Future-derived MFE/MAE, barrier-first, false-ignition, and capture outcomes enter the separate
post-hoc label path and can never rewrite the causal frame.

The sidecar has no broker, account, candidate, gate, order, or position adapter. Its failure cannot
block recording. `GRADIENT_BOOSTED` is a causal residual-stump booster
(`TASTYCAST_CAUSAL_STUMP_BOOST_V1`) and `TEMPORAL` is Holt on log-price
(`TASTYCAST_CAUSAL_HOLT_TEMPORAL_V1`); both use only samples at or before the decision timestamp.
Direction agreement is a **weighted** vote that excludes Prior and near-zero expected returns.
HIGH quality additionally requires at least three directional voters and is never assigned in
US after-hours **CHOP**. Quality is scored on the 300-second trade horizon (SIM hold 180–900s),
not the mean of 60s–30m. The sidecar and lookback skip the 8-member ensemble when
`after_hours_chop_skip` is true; prices and matured-outcome resolution still run. Trailing
per-model Brier (`TASTYCAST_MODEL_SKILL_V1`) blends 70% skill / 30% regime weights after 30
matured observations per model/horizon; that blend cannot see the current forecast's own outcome. The rich latest projection retains the six curve points needed by
the UI; its immutable journal omits those deterministically reconstructable intermediate points.
Matured horizons are scored with Brier score, log loss, absolute/squared return error, P10–P90 and
P25–P75 coverage, mean quantile loss, and approximate CRPS.

It retains only a 15-minute per-symbol price window, coalesces predictions to configured decision ticks, uses restart-specific derived journals, publishes `HYBRID_READ_ONLY`/SIM/PROD authority while fresh, hard-codes broker-write capability to `NONE`, and publishes simulation capability separately. Incoming quote/trade/chain events update only their owning symbol projection rather than cloning accumulated market state into every symbol builder. The mover-history rail is retained once by the primary operating builder and copied into output projections only at publication, rather than being stored independently by every symbol builder. The prior immutable read snapshot is released before the next `SnapshotBuilder` mutation, preventing `Arc::make_mut` from copying the full market map on every tick. Journal consumption is additionally divided into bounded 2,000-record/100-ms processing slices, so atomic publication and freshness transitions cannot be starved by a continuously growing stream. Shared snapshot state is synchronized only at publication time for the visible/focused symbols. A live regular-hours sample after the per-event corrections held projection age below about 1.1 seconds and source freshness near 62 ms; after shared mover-history consolidation, the initial engine sample was about 36 MB RSS and 8% CPU.

On a cold restart, historical source frames rebuild bounded state but do not generate duplicate
derived mover/prediction journals. The price feature window is rebuilt for fifteen minutes, while
the selected baseline is warmed only over the final minute because old prediction outputs are not
future model inputs. Older high-frequency quote/trade/Greek frames are still checksum-verified and
decoded, but are not applied after they can no longer affect any retained consumer. Inside the
historical window, recovery applies at most one event per symbol/type/second, matching the bounded
feature resolution; every event is applied again inside the five-second live boundary. Low-frequency
summaries, option-chain selections, and subscription state remain applied. Derived persistence
starts only after the source reader is within five seconds of the live tail. The status projection
exposes recovery state and suppressed/skipped-event counters. This prevents restart-only evidence
amplification; a compact warm checkpoint remains a further latency optimization.

Read-only transport health and simulated-execution authority deliberately use different freshness
limits. The view may remain connected while source age is at most thirty seconds, but candidate
selection is enabled only after recovery is complete and source age is at most five seconds.
Position-policy evaluation is capped at one decision per position/second. UI maturity history and
the durable `position-updates.t6j` journal retain one representative update per five-second bucket,
plus every manager-action or position-status transition. A 2026-09-17 pre-fix smoke that selected
five SIM positions while trailing the source and wrote 418 MB of tick-frequency position updates is
preserved as rejected qualification evidence; it is not accepted performance or readiness evidence.

The following larger path is now implemented as one continuous SIM-only process:

```text
live tastytrade feed
  → dynamic daily roster
  → fresh option subscriptions
  → continuous session engine predictions
  → fresh option-authority bridge + ScenarioSets
  → contract/spread distributions
  → bounded candidate selector
  → deterministic atomic simulated exchange
  → managed positions + subscription pins + directional path state
  → in-progress unvalidated session research
  → continuously published UI views
```

Accordingly, an active `CONNECTED` / `ACTIVE_SIMULATION_EXECUTION` view proves that the continuous
SIM components are attached in addition to transport/schema health. It does not prove a completed
full-session qualification, calibrated probability, model edge, setup validation, or live broker
execution. Symbols without fresh options remain reference-only and cannot produce a SIM order.

The published `positions[]` collection is a bounded portfolio-wide book, not a symbol-local count.
The Open Positions panel therefore remains useful from the primary SPY view. Selecting a row requests
the position symbol's authoritative projection; only then does the chart bind that position's exact
legs and maturity history to the selected underlying.

These are explicit boundaries. Tasty 6 does not manufacture strikes, Greeks, positions, validation, profitability, or live readiness to fill a missing stage.

---

## 3. Physical system shape

Tasty 6 is currently a **modular Rust workspace plus a React UI**, not a mesh of network
microservices and not one always-running trading daemon. The ordinary session is deliberately
RAM-first:

- normalized event transport, logs, working journals, checkpoints, and research outcomes live in
  a capped tmpfs session;
- `tasty6-live-state` owns one in-memory SQLite database and fans out current projections over
  mode-0600 Unix sockets;
- the session engine and qualification sidecar publish snapshots without live projection files;
- only changed compact learner state, compact summaries, and nonempty safety-critical journals may
  reach persistent storage at clean shutdown; and
- the transient session tree is deleted after verification and compaction.

Durable `.t6j` journals, manifests, JSON/JSONL, SQLite evidence databases, and Zstandard archives
remain supported for explicit capture, replay, golden fixtures, and offline qualification. Their
availability does not make them part of normal live retention.

During a scheduled market session, the long-running processes are the read-only recorder, the
non-networked TastyCast sidecar, the single-owner live-state process, the trade-qualification
sidecar, the continuous session engine, the Vite UI on `127.0.0.1:4173`, and the read-only
projection stream on `127.0.0.1:4175`. The multi-expiry volatility service is separate and
shadow-only. Wave is an optional replay/sidecar path rather than a broker-facing daemon. The
optional ARM lease API uses `127.0.0.1:4174` only when deliberately and separately started.

Transport and producer processes may start and stop independently. Their expected topology is:

```text
session engine + TastyCast + qualification
                   │
                   ▼
       tasty6-live-state (SQLite :memory:)
          ingest socket     subscribe socket
                   │
                   ▼
      read-only projection server :4175
                   │ REST/SSE
                   ▼
        Vite same-origin UI/proxy :4173
                   │
                   ▼
             React read-only UI

tmpfs compatibility files exist only for bounded startup/recovery paths
optional volatility/Wave evidence remains shadow/research
ARM API and live gateway: separate, disabled by default
broker writes: NONE
```

The broader diagram below shows both the normal transient route and the explicit capture/replay
fork. It does not claim every research stage is resident or active at once.

```text
                      tastytrade REST + DXLink
                                │
                                ▼
                      normalize/discard raw frame
                                │
                    normalized.t6j in capped tmpfs
                                │
              ┌─────────────────┴─────────────────┐
              ▼                                   ▼
 mover/TastyCast/Wave/surface              explicit operator capture
              │                            raw + normalized journals
              ▼                                   │
 option candidates + fly-by-wire                  ▼
              │                          deterministic replay/golden
              ▼
 conservative simulated exchange
              │
              ▼
 position manager + attribution/kill
              │
       ┌──────┴─────────────────────┐
       ▼                            ▼
in-memory UI state       online learner updates aggregate,
       │                 discards individual outcome
       ▼                            │
 React browser                       ▼
                        compact policy + safety ledger

isolated live gateway remains separate and disabled
```

The pipeline is event-driven at its domain boundary, but it is orchestrated mainly by CLIs and scripts rather than a distributed event bus. JSON reports are frozen outputs, not mutable shared memory.

### Market data versus simulated execution

Tasty 6 does not simulate the incoming underlying or option market when evidence is labeled
real-market data. Quotes, trades, summaries, Greeks, and reference records originate from
tastytrade/DXLink. In a normal session they are transient observations; in an explicit capture
campaign they are stored immutably. Replay changes the clock and delivery source, not the recorded
values.

Orders and positions are a separate authority:

```text
recorded or currently arriving broker market data
                         │
                         ▼
          prediction and option evaluation
                         │
             ┌───────────┴───────────┐
             ▼                       ▼
     simulated exchange       isolated live gateway
     modeled fills/costs      actual broker only when
     SIM positions            every safety gate is enabled
```

The retained results discussed in this document use actual recorded market inputs but simulated fills, fees, slippage, orders, and positions. “Real market” never means “real execution.”

---

## 4. Repository and executable map

### 4.1 Libraries

| Package | Responsibility |
|---|---|
| [`core`](core) | Event envelopes, typed IDs including `ScenarioSetId` and volatility identities, evidence-authority levels, clocks, canonical config hashes, operating permissions, decision lifecycles, candidate evidence, streaming digests, and ARM leases. |
| [`control`](control) | Deterministic broker-independent fly-by-wire supervisor, reviewed profiles, safety/mission modes, interlocks, and bounded SIM setpoints. |
| [`journal`](journal) | Framed append-only journal, checksum validation, manifests, archives, retention dry-runs, evidence ledger, and recursive checksum-backed session storage reports. |
| [`market`](market) | Keyring credentials, tastytrade read-only REST, bounded chain selection, DXLink parsing/streaming, raw/normalized recording, bounded dynamic option-root subscriptions, broker reconciliation, and the separately used broker-write client. |
| [`replay`](replay) | Raw/normalized replay, replay clock and speeds, fault injection, compact snapshot rebuild, deterministic hashes, and browser projection. |
| [`movers`](movers) | Point-in-time mover features/ranks and the stateful daily 10-up/10-down roster. |
| [`prediction`](prediction) | Causal fixed baselines, explicit dispositions, delayed outcome fields, and scoring metrics. |
| [`tastycast`](tastycast) | Read-only causal ensemble, state-space estimate, regime classification, frozen weights, four-horizon distributions, deterministic paths, adaptive conformal intervals, barrier surfaces, immutable V4 model/served forecast contracts, skill matrices, and campaign evidence. |
| [`wave`](wave) | Wave identities and contracts, action scanning, OI terrain, causal flow windows, focus allocation, wave detection, specialist controls, barrier races, attack selection, management, labels, learning, accelerator equivalence, qualification, and read-only research-agent schemas. |
| [`volatility`](volatility) | Black-76 pricing/inversion, parity forwards, raw-SVI surfaces, arbitrage diagnostics, expected realized variance, VoV, and `VRP*`. |
| [`structure`](structure) | Point-in-time OI-conditioned gamma, vanna, charm, sign-confidence, and volatility-regime research state. |
| [`variance`](variance) | Strategy-local variance permissions and expressions, latched breakers, and frozen-population qualification. |
| [`options`](options) | Option authority, immutable frozen ScenarioSets, Greek-based repricing, four vertical-spread families, path evaluation, calibration, filters, Pareto/ranking, and contract/spread UI projections. |
| [`simulation`](simulation) | Simulated-order state machine, quote ingestion, conservative fills, costs, partial fills, expiry/cancel behavior, and reconstruction. |
| [`positions`](positions) | SIM/LIVE-separated managed positions and deterministic exit-policy evaluation. |
| [`platform`](platform) | Research populations, validation/promotion, registry, live gate, risk/health, submission chain, twins, automation checks, and bounded work lanes. |

### 4.2 Applications

| Executable | Role |
|---|---|
| `tasty6-validate` | Build-0 contract/config verification. |
| `tasty6-journal` | Verify, dump, finalize, archive, restore, retention dry-run, and checksum-backed per-session storage qualification. |
| `tasty6-learning-compiler` | Joins completed forecast/outcome and SIM-trade evidence into the bounded cross-session learning database, skill maps, daily report, and shared conformal checkpoint. |
| `tasty6-forecast-lookback` | Causal walk-forward re-forecast of session journals. Buckets quote times to `--stride-seconds` and forecasts symbols in parallel at each bucket so skill stays causal. Writes lookback/atlas JSON plus a per-member scoreboard (n, direction hit, Brier, mean |μ|, mean σ) by RTH/after-hours, quality, and horizon. Calibration write is fail-closed unless HIGH direction clears the gate. |
| `tasty6-storage-controller` | Plans or applies exact-child deletion of older verified transient sessions while protecting current, recent, golden, symlinked, and unverified targets. |
| `tasty6-recorder` | Read-only tastytrade production capture; no order capability. |
| `tasty6-replay` | Raw replay, normalized replay, comparison, and UI projection. |
| `tasty6-movers` | Mover computation, ranking evidence, and tracking roster. |
| `tasty6-predict` | Baseline evaluation, complete prediction stream, and after-hours evaluation. |
| `tasty6-forecast-sidecar` | Independently tails the normalized market journal, consumes only the bounded active-symbol focus, publishes immutable ensemble forecasts/outcomes and atomic latest state, persists/validates bounded conformal state in V2, and has no broker-write dependencies. After-hours CHOP skips `forecast_at` while prices and outcome resolution continue. |
| `tasty6-wave` | Consumes chronological causal `WaveFrame` JSONL, executes the deterministic SCAN → DETECT → FOCUS → ATTACK → MANAGE path, emits `WaveEvaluation` JSONL, and optionally publishes bounded latest state with SIM-research-only authority. |
| `tasty6-wave-research` | Builds replay-only wave labels, horizon/factor residual artifacts, chronological specialist reports, identical-opportunity qualification reports, and content-bound SIM activation artifacts without a manual bypass. |
| `tasty6-wave-tactical` / `tasty6-wave-research-agents` | Optional strict-schema OpenAI Responses hosts with `store: false`; tactical tools are read-only and post-session agents can propose only bounded replay experiments. |
| `tasty6-label` | Delayed forecast outcomes and metrics. |
| `tasty6-option-model` | Causal prediction-to-option-surface bridge, frozen ScenarioSet construction, authority report, candidate inputs, and rich `contracts[]` projection. |
| `tasty6-candidates` / `tasty6-candidate-stream` | Two-leg generation, evaluation, ledger events, and rankings. |
| `tasty6-sim-exchange` | Simulation against replay or growing real normalized journal; never routes a broker order. |
| `tasty6-positions` | Fill handoff, recovery, replay management, policy evaluation, and soak tests. |
| `tasty6-engine` | Full-simulation evidence-bundle assembly and completeness. |
| `tasty6-research-project` / `tasty6-research` | Streaming research population projection and reproducible metrics. |
| `tasty6-registry` | Validate, publish, inspect, rebuild, review, expire, or retire setup versions. |
| `tasty6-shadow-gate` | Fail-closed gate evaluation without routing. |
| `tasty6-qualify` | Performance and recovery qualification. |
| `tasty6-live-gateway` | Reconciliation, read-only position projection, non-routing safety verification, ARM API, and explicitly enabled submission. |
| `tasty6-twin-analyze` | Governed live-versus-simulation comparison. |
| `tasty6-projection-server` | Loopback-only read-only REST/SSE projection service; subscribes to the in-memory snapshot fan-out, coalesces changes, and rejects contexts not echoed by the authoritative projection. |
| `tasty6-live-state` | Owns the bounded in-memory SQLite current-state database and private Unix-socket snapshot fan-out; no broker or durable market-data authority. |
| `tasty6-session-engine` | Follows a growing normalized journal, derives bounded mover/baseline state, publishes the TastyCast focus roster, attaches fresh ensemble, V4, and optional Wave evidence, executes bounded atomic simulated orders, manages SIM positions, persists derived run journals, and atomically publishes PROD/SIM/read-only focused views. It has no broker dependency or broker-order capability. |
| `tasty6-volatility`, `tasty6-volatility-journal`, `tasty6-variance-sim`, `tasty6-volatility-qualify` | Build and qualify replay/shadow volatility evidence, bind permitted defined-risk SIM expressions, and emit shadow hedge/attribution evidence. They have no broker-write capability. |

The main orchestration lives in [`scripts`](scripts). `run-qualified-complete-pipeline.sh` requires a
passing Build-3 marker and refuses to publish any projection whose broker-write capability is not
`NONE`. `run-read-only-market-session.sh` starts one bounded production-data recorder, the
in-memory live-state owner, the read-only forecast sidecar, the shadow trade-qualification sidecar,
and the SIM-context session engine. It requires tmpfs, suppresses raw and forecast evidence
journals, caps transient session bytes, and never starts ARM, Wave activation, or the live gateway.
Wave evidence is attached only when a separately produced state directory is supplied.
`sim-morning-readiness.sh` separately reports infrastructure readiness and prediction-driven
simulation readiness. `tasty6-market-session.timer` starts the production-data/read-only-broker/SIM
path at 08:15 America/Chicago on weekdays. `start-tasty6-ui.sh` requires locked dependencies and an
authoritative projection. Service definitions are under [`ops/systemd`](ops/systemd).

---

## 5. Architectural invariants

1. **Observed market truth is never rewritten.** Normal sessions normalize in memory and discard
   raw payloads. When an operator explicitly enables capture, provider payloads and canonical
   events are immutable and separately identified.
2. **Derived objects have lineage.** Session, causation/correlation, origin, decision time, config hash, and code version are mandatory at the event boundary.
3. **Raw and normalized replay converge.** Raw replay tests the normalizer; normalized replay accelerates research; qualified downstream hashes must agree.
4. **Prediction precedes option expression.** Options consume a frozen underlying forecast and cannot rewrite it.
5. **No decision silently disappears.** Prediction, outcome, candidate, gate, and order status are independent dimensions.
6. **Simulation and live state are separate.** Sim fills/positions never become broker fills/positions.
7. **Research cannot route orders.** Replay/research/simulation/shadow permissions omit `SubmitBrokerOrder`; the browser never owns credentials.
8. **Uncertainty fails closed.** Stale or missing data blocks authority rather than triggering an optimistic fallback.
9. **Models and policies are versioned.** Cost, fill, scenario, exit, calibration, label, validation, and risk changes create new evidence versions.
10. **Simulator changes are governed research.** Live/twin divergence leads to an offline experiment and new fill-policy version, never silent historical restatement.
11. **TastyCast remains the control.** Wave evidence cannot replace the served forecast, invent a
    candidate, or bypass `consider()`, risk, position, or broker gates.
12. **AI has no authority.** OpenAI tactical and research-agent outputs are immutable shadow evidence
    or experiment proposals, never policy, promotion, risk, execution, or broker commands.
13. **RAM is the default working medium.** Routine ticks, forecasts, outcomes, logs, projections,
    and research rows stay transient. Crossing into durable storage requires a named compact-state,
    operational-summary, safety-ledger, or explicitly promoted golden-fixture policy.
14. **Learning is not permission.** Online outcomes may change bounded exploration scores, but
    cannot bypass construction, freshness, liquidity, risk, fly-by-wire, or broker boundaries.

See [`core/src/permissions.rs`](core/src/permissions.rs) and [`platform/src/lib.rs`](platform/src/lib.rs).

---

## 6. Event, identity, time, and lifecycle contracts

[`core/src/event.rs`](core/src/event.rs) defines:

```text
EventEnvelope
  event_id, event_type, schema_version
  session_id, causation_id?, correlation_id
  origin
    MARKET: source_id, channel_id, source_sequence?, source_timestamp, receive_timestamp
    DERIVED: producer_component, producer_sequence
  decision_timestamp
  config_hash, code_version
  payload
```

Version-1 validation rejects unknown schemas, empty identities, malformed hashes, incomplete origins, and market receive times before source times. IDs are strongly typed in [`core/src/ids.rs`](core/src/ids.rs); configuration is canonically serialized before hashing in [`core/src/config.rs`](core/src/config.rs).

Time has three meanings: **source time** from the provider, **receive time** at Tasty 6, and **decision time** for causal derived work. Replay uses fixed/replay clocks. Freshness checks do not use browser animation time. Deterministic money/accounting uses integer micros; floating point is reserved for bounded model output.

[`core/src/lifecycle.rs`](core/src/lifecycle.rs) keeps separate dimensions:

- prediction: `PREDICTED`, `ABSTAINED`, `INELIGIBLE`, `EXPIRED_BEFORE_PREDICTION`;
- candidate generation/selection;
- outcome: pending, labeled, or invalid;
- gate: promoted, rejected, abstained, or expired;
- venue: simulation versus live; and
- order: `CREATED`, `SUBMITTED`, `ACKNOWLEDGED`, `PARTIALLY_FILLED`, `FILLED`, `REJECTED`, `CANCEL_PENDING`, `CANCELLED`, or `EXPIRED`.

### Complete predictive stream

For a configured run, completeness is measurable:

```text
every configured symbol
× every scheduled decision frame
× every configured horizon
× every configured model
= exactly one explicit prediction disposition
```

Candidate, execution, and live populations may be narrower; they do not redefine prediction completeness.

---

## 7. Market acquisition and normalization

### 7.1 Credentials and environments

[`market/src/credentials.rs`](market/src/credentials.rs) loads credentials from GNOME Secret Service under `io.chainhunter.tastytrade`, username `prod` or `cert`. Secrets are `SecretString` values and debug-redacted. Production and certification endpoints differ. Certification does not provide the needed market data, so `tasty6-recorder` refuses certification capture.

### 7.2 Read-only capture

[`apps/tasty6-recorder/src/main.rs`](apps/tasty6-recorder/src/main.rs) performs REST authentication, reference/session/trading-info lookup, active-equity validation, bounded chain selection, DXLink token acquisition, stream capture, normalization, ending-session capture, and integrity summary.

The default discovery list is the 81-symbol universe in [`config/mover-universe.txt`](config/mover-universe.txt), bounded by `--max-mover-symbols` (default 100). Option work is separately bounded to 20 roots × 12 contracts = 240 option streamer symbols. The primary symbol supplies the safe initial option subscription; a frozen detailed roster can be supplied through `--option-underlyings-file`.

Dynamic mover option rotation is available in the recorder but is disabled in the current scheduled
SPY canary to keep network and option hydration bounded. Canonical DXLink events enter the
in-process mover engine only after framed normalization. In dynamic mode, three persistent
30-second session-ranking frames admit a mover; the control plane obtains the underlying quote and
detailed chain through read-only REST, selects the bounded chain, records canonical reference
evidence, and emits a non-reset DXLink add/remove delta. Contract selection refreshes every 900
seconds by default, and REST access tokens refresh before expiry.

The 4,096-event observer queue applies backpressure rather than dropping mover inputs. Normal
RAM-first operation counts and normalizes each provider frame, then discards its raw bytes. An
explicit capture campaign instead preserves single-owner raw-before-parse ordering. No part of this
control plane contains account or order capability.

Underlyings receive Quote/Trade/Summary. Selected options receive Quote/Trade/Greeks/Summary.

### 7.3 Integrity and qualified session

The recorder counts local transport gaps, malformed frames, orphan results, repetition diagnostics, connection/session transitions, and provider sequence when available. Provider sequence was unavailable in the accepted session, so the claim is zero **local** gaps, not provider-global completeness.

The historical local artifact `data/recordings/session-20260916-SPY/acceptance-report.json` records
145,770 raw records, 145,055 feed frames, 284,826 feed/market events, 284,855 canonical records,
zero local gaps/malformed/orphaned records, regular open at `13:30:00Z`, close at `20:00:00Z`, twelve
option contracts, and verified checksums. Bulky session evidence is retention-managed and is not a
tracked repository file.

### 7.4 Extended hours

Overnight eligibility comes from broker metadata and can be required. During overnight replay, cached regular-session trades are excluded from the live price path so a stale regular print is not shown as current overnight activity. Extended-hours capture can test acquisition and baseline prediction; it does not establish regular-session option liquidity, fresh Greeks, or strategy validity.

---

## 8. Journal, storage, replay, and memory discipline

### 8.1 Journal format

[`journal/src/frame.rs`](journal/src/frame.rs) implements journal version 1:

```text
16-byte header: magic T6JNL001 + version/reserved
repeated record:
  u32 encoded body length
  versioned JSON JournalRecord body
  32-byte SHA-256 digest of body
```

The inner event envelope must match the outer record ID/schema/type. Bodies are capped at 64 MiB. Batches flush and `sync_data`. Normal writer mode holds an exact duplicate-ID set; append-only high-volume mode avoids a session-sized set, still rejects batch duplicates, and receives a full audit when the final manifest is built.

[`journal/src/manifest.rs`](journal/src/manifest.rs) records and verifies file size, record count, SHA-256, journal version, every frame, and finalization time. Manifest writes use `.partial` then atomic rename.

### 8.2 Storage policy

[`config/storage-policy.json`](config/storage-policy.json) defines:

| Store | Normal-session policy |
|---|---|
| Transient session | `$XDG_RUNTIME_DIR/tasty6/sessions` on tmpfs; hard cap 1 GiB; swap prohibited for the service cgroup |
| Raw provider payload | Normalize in memory, count ingress, then discard; no raw journal |
| Normalized bus and working state | Framed/checksummed in tmpfs, verified at shutdown, then deleted |
| Forecast and motion outcomes | Learn online in bounded RAM and discard each matured example |
| UI state | Single-owner in-memory SQLite plus private Unix-socket fan-out; no normal live projection files |
| Compact learner state | Persist only changed calibration files and the bounded research-only mirror policy |
| Safety/operations | Persist small summaries and nonempty simulation, position, operator-command, and fly-by-wire journals; 10 MiB target per class/session |
| Offline database | Disabled in the live policy; created only for an explicitly staged research campaign |
| Golden replay | Operator-selected only; at most five compressed, checksum- and restore-verified fixtures |

`scripts/run-read-only-market-session.sh` refuses to start unless the runtime root is tmpfs with at
least 1 GiB available. It starts every working process inside that transient tree, watches the total
tree size, fails SIM closed at the cap, verifies the normalized bus, copies only the allowlisted
compact state and safety evidence, writes a small session summary, and deletes the exact session
tree. Raw provider frames, forecast/outcome journals, research rows, logs, and ordinary UI
projections never enter persistent session storage.

The online learner resolves forecast horizons and mirror checkpoints while the session is active.
The mirror learner observes exact reversed-leg pairs at 15, 30, 60, and 180 seconds, updates no
more than 512 cells in each bounded layer, increments discard counters, and retains no raw outcome.
Its clean-shutdown artifact is `data/learning/online-mirror-policy.json`, carries
`RESEARCH_ONLY_NO_EXECUTION_AUTHORITY`, and may rank exploration in a later session. It cannot
promote a setup or relax a safety gate.

At most five explicitly selected golden sessions may bypass ordinary disposal, and only after
manifest, SHA-256, archive round-trip, and replay-restore checks. The explicit
`scripts/learn-and-compact-backlog.sh --apply` path exists for legacy disk-backed sessions: it
verifies both market journals, compiles bounded learning, and invokes guarded deletion only after a
valid marker exists. It is not called by the RAM-first runner.

The 2026-09-30 post-learning purge removed legacy recordings, replay copies, smoke evidence, UI
history, and the historical example database after bounded calibration/policy state was preserved.
Persistent `data/` fell from about 11 GiB to about 9.6 MiB. This deletion is irreversible from the
workspace; the retained summaries and migration reports describe what crossed the retention
boundary.

### 8.3 Raw and normalized replay

`tasty6-replay raw` reconstructs normalization from `raw.t6j`; `tasty6-replay normalized` rebuilds downstream state directly from `normalized.t6j`. The first catches normalization accidents; the second accelerates model/strategy research. They must agree on lineage-neutral downstream hashes.

Replay supports 1×, 5×, 10×, 50×, MAX, and STEP plus duplicate, drop, delay, reorder, disconnect, corrupt-segment, and restart fault injection. Code is in [`replay/src`](replay/src) and [`apps/tasty6-replay/src/main.rs`](apps/tasty6-replay/src/main.rs).

### 8.4 Bounded hot state

The former leak—serializing the entire accumulated market map after every event—is removed. Current bounds include:

- SHA-256 in 64 KiB chunks;
- streaming readers and JSONL projection;
- no session-sized writer ID set in append-only mode;
- 4,096 recent raw-payload digests for diagnostics;
- one mover sample per symbol per second;
- twice the longest non-session window, plus one session anchor;
- a rolling ten-minute browser history with the latest authoritative observation per one-second
  bucket and a hard 601-point cap;
- latest option state rather than a full copy after every tick; and
- a five-second-coalesced position maturity trail capped at 120 observations per position instead
  of every mark/tick; older position-manager journals contain only their formerly persisted latest
  state;
- no more than 128 motion-lab arms open or pending and 50,000 deduplication identities;
- no more than 512 online learning cells in each aggregate hierarchy; and
- completed or aborted motion positions removed from both the position manager and outer runtime
  maps so experiment volume cannot create a retained-position leak.

Retained measurements show a 483,193,208-byte journal finalized/verified at roughly 17,700 KiB peak RSS and 74,763 research rows projected at roughly 29,056 KiB. These are host-specific observations, not universal guarantees.

---

## 9. Market movers and daily focus roster

[`movers/src/lib.rs`](movers/src/lib.rs) computes configurable 1-minute, 5-minute, 15-minute, and session observations. Fields include absolute/relative return, volume ratio, realized/IV change when present, overall and directional rank, prior rank, velocity, persistence, spread quality, freshness, score, status, snapshot, config hash, and code version.

Status is `MOVER`, `NEAR_MOVER`, `NON_MOVER`, or `INELIGIBLE`; direction is up/down/flat. The bounded workflow ranks the full universe every 30 seconds and durably keeps the top ten gainers and decliners per window. Feed activity is coalesced to one sample per symbol per second.

[`movers/src/tracking.rs`](movers/src/tracking.rs) implements:

- ten up and ten down slots;
- entry after rank 1–10 persists for three frames;
- five-minute minimum hold;
- retention through directional rank 20 while fresh/eligible;
- reset from the broker `open-at` trading-session date; and
- permanent pins for open SIM/LIVE position symbols.

Pins may expand the roster beyond twenty because risk management outranks discovery capacity. `tracking.t6j` records lifecycle evidence; `tracking-roster.json` is the compact current roster.

The operating mover rail is deliberately narrower than raw discovery. A symbol is exposed as a
clickable predictive-path mover only when it is in the current focused roster and the selected
model/horizon has produced an authoritative forecast for it. The session engine joins each rail
card to that symbol projection's actual `modelUpProbability`; it does not display a placeholder
probability. Raw rank observations such as `NON_MOVER` symbols can still be journaled and published
as non-operating detail evidence, but they cannot strand the operator on an `AWAITING_BUILD_4`
chart. If a selected symbol leaves the focused predictive roster, the browser returns to the root
operating projection.

```text
up to 100 discovery underlyings
             │
       30-second ranking
             │
  top 10 up + top 10 down
             │
 prediction + chain + option modeling
```

[`market/src/subscription.rs`](market/src/subscription.rs) implements the bounded lifecycle `DISCOVERY_ONLY → HYDRATING → OPTION_ACTIVE/PINNED_POSITION → RELEASING/UNSUBSCRIBED`. It emits minimal add/remove deltas, enforces twenty roots, twelve contracts per root, and 240 option symbols, and defers release while a position pin exists. [`market/src/dxlink.rs`](market/src/dxlink.rs) applies those deltas without a feed reset and journals every accepted transition. Complete initial/reconnect subscriptions are split into no more than 200 event topics per provider frame; only the first chunk resets provider state.

The sole DXLink reader owns raw capture, canonical normalization, keepalive, subscription mutation,
and transport recovery. During the declared regular-session activity window, twenty seconds without
actual `FEED_DATA` journals `STALE`, closes the socket, and enters bounded reconnect backoff. A
ten-second incomplete-handshake deadline and five-second write deadline cover silent control-plane
failures. Reconnect retains the latest complete subscription and publishes `RECONNECTED` only after
that subscription has been restored. A provider `ERROR` frame from an expired or half-open
connection is also reconnectable with the same bounded backoff rather than process-fatal; SIM
remains fail-closed until quotes and Greeks are fresh.

`MoverEngine → DailyMoverTracker → raw-first REST hydration → OptionSubscriptionManager → DXLink
delta` remains in-process but no longer sits on the socket's event-delivery path. The mover
controller independently tails the normalized bus (tmpfs in normal operation). REST quote/chain hydration may
therefore delay a warm roster update without blocking socket reads, keepalives, or canonical
journaling. The 2026-09-24 regular-session freeze that motivated this boundary is retained as
incident evidence. The rebuilt release subsequently stayed healthy beyond the old freeze point and
survived a controlled half-open test on the full twenty-root roster: stale detection, disconnect,
backoff, authentication, chunked subscription restoration, and fresh data recovery completed in
about six seconds without replacing the recorder process. SIM remained stale/paused during the gap
and resumed only after fresh canonical evidence arrived.

The recorder also accepts `--position-pins-file`, reloads it on every mover frame, and fails closed on missing or malformed configured input. It accepts `symbols[]`, a string array, or open rows from `positions[]`; closed rows do not pin. `run-read-only-market-session.sh` creates and shares this file with the session engine. The continuous SIM position manager now atomically publishes its open symbols into that shared file; live broker positions remain a physically separate, unavailable authority.

---

## 10. Prediction and delayed labels

[`prediction/src/lib.rs`](prediction/src/lib.rs) implements fixed prior, 60-second momentum, 60-second mean reversion, logistic direction, and return-regression baselines. The after-hours preset uses five-second decisions, 60-second lookback, 1/5-minute horizons, and 15-second sample freshness; qualified pipeline configurations may differ and are identified by hash.

Each prediction records symbol, decision time, horizon, model/version, disposition/reason, source snapshot/price/time, lookback return, probability up, expected return, outcome state, and config hash. Only data available at decision time may enter features. Missing/stale history or a symbol outside the detailed roster produces an explicit abstention/ineligibility.

The session engine still preserves the complete baseline disposition stream. When fresh sidecar
evidence exists, the browser's selected underlying cone is instead the regime-aware ensemble and
is labeled `AVAILABLE_UNVALIDATED_ENSEMBLE`; it falls back to baseline/unavailable semantics rather
than inventing ensemble evidence.

[`tasty6-session-engine`](apps/tasty6-ops/src/bin/tasty6-session-engine.rs) now applies those same
baseline models continuously to a growing normalized bus. It records every model × horizon
disposition in a working `predictions.t6j`, publishes only the configured active model/horizon to
the operating chart, and evaluates each symbol at most once per configured prediction tick. In
normal operation that journal and each restart-specific derived run live in tmpfs and are discarded
after online learning; explicit offline campaigns may retain them.

TastyCast V4 is adopted as a frozen research program
([`docs/programs/TastyCast_V4_Master_Program.md`](docs/programs/TastyCast_V4_Master_Program.md),
ADR-0017). Identity is a multi-model forecasting center, not a single predictor. V3 controls A0–A5
are frozen. `ModelForecast` and `ServedForecast` are additive contracts in
[`tastycast/src/v4.rs`](tastycast/src/v4.rs); they do not replace the served `TastyCastForecast`,
and `HARD_AUTHORITY` is never live-order permission. V4.1 rebuilds a hierarchical skill matrix and
residual-correlation artifact as `RESEARCH_ONLY_NO_PROMOTION_AUTHORITY`; they cannot change the
V3.4 router, compatibility, SIM, or LIVE. V4.2 can evaluate a frozen campaign with anytime-valid
Brier-delta evidence; assigned lifecycle is capped at `REVIEWABLE` and never implies LIVE.
The Research tab and Models tab may render a V4 Forecast Center from that evidence
([`ui/src/components/ForecastCenter.tsx`](ui/src/components/ForecastCenter.tsx)); it cannot prune
or authorize LIVE. Absence of `v4ForecastCenter` is displayed honestly; the browser does not invent
A0–A5 rows. The operator Overview `TastyCastPanel` remains the served ensemble only.

[`tasty6-forecast-sidecar`](apps/tasty6-forecast-sidecar/src/main.rs) consumes the same normalized
journal through an independent bounded reader. It never rewrites a prior forecast. Each raw vintage
starts with a deterministic ID derived from symbol, decision time, snapshot, ensemble version, and
config hash. The V2.1 ID additionally binds the exact causal cross-market snapshot; when
adaptive conformal evidence is attached, the final ID also binds the exact calibration-state
snapshot digest. A separate causal `AdaptiveDirectionCalibrator` maps served P(up) from matured
horizon outcomes (raw P(up) retained). Interval conformal still never promotes a forecast to
`ACCEPTED_CALIBRATED`; direction auto-calibration may, once it has enough samples. Ensemble
members stay raw. Signal invalidation on open SIM positions arms only after a post-fill valid
forecast mark, then a later flip; lingering ABSTAIN through the grace window does not dump the
trade. SIM structure advice is credit-first for both strong and moderate archetypes. Modeled option
Directional target/stop events feed `consider()`. Stops require
two consecutive marks and do not fire during invalidation grace. Daily SIM loss is seeded from the
research ledger so a restart does not reset the $500 cap.
Its 15-second cadence is deliberately slower than market ingestion; newest observations update
bounded state while forecast work cannot apply backpressure to the recorder. Regime weights are
versioned constants, not weights learned from the outcome being predicted.

[`AdaptiveConformalCalibrator`](tastycast/src/lib.rs) is the implemented TastyCast V2.0 uncertainty
layer. It accepts an observation only after that forecast horizon has matured. State is pooled by
horizon across the bounded focus roster, capped at 512 outcomes per horizon, and requires 30 before
activation. Until then the forecast is explicitly `WARMING` and the served interval is identical to
the raw ensemble interval. Once active, finite-sample-corrected empirical 50th and 80th percentiles
of past absolute P50 residuals produce the served central 50% and 80% intervals. Raw quantiles remain embedded in
the immutable forecast, while raw and served coverage are tracked independently. The calibrator is
atomically checkpointed in a shared cross-session learning directory, validates its version/bounds
on restore, and cannot change a previously journaled forecast. The verified learning compiler can
reconstruct that checkpoint from compact retained forecast/outcome joins; deleting ordinary session
journals therefore does not reset learned interval widths.

This is online interval calibration, not validation of predictive edge. Probability-up is not
silently recalibrated, and `AVAILABLE_UNVALIDATED_ENSEMBLE` remains the operating disposition.
Cross-market features are now captured causally but are not yet consumed by the production
ensemble. Future V2 phases—trained boosted challengers, multivariate model consumption, causal
direction-probability calibration, mixture-of-experts routing, foundation-model shadow members,
joint price/volatility forecasts, and path-event probability forecasts—must each earn authority
through chronological evidence. No unavailable member receives a synthetic artifact or nonzero
weight.

[`apps/tasty6-label`](apps/tasty6-label) emits separate immutable outcomes after the horizon is observable. Metrics include completeness counts, Brier score, log loss, direction accuracy, return MAE, quantile coverage, and calibration buckets. Original predictions are never rewritten with future knowledge.

Chronological holdout, purge/embargo, regime stability, multiple-testing correction, and cost stress belong to validation; they cannot be inferred from one replay.

### 10.1 Strike crossing and first-passage evidence

TastyCast V3.0 augments terminal price distributions with a standardized first-passage surface. It
does not train one model per literal option strike. Each immutable forecast publishes upside and
downside barriers at `0.5σ` through `3.0σ` and evaluates a dedicated barrier grid at
30s/1m/2m/3m/5m/7.5m/10m/15m/20m/30m:

```text
P(touch barrier by horizon)
P(terminal price beyond barrier)
conditional P25/P50/P75 first-touch time
```

The baseline uses the served ensemble drift and quantile-implied volatility in a deterministic
first-passage approximation. It is explicitly
`ANALYTICAL_BASELINE_UNCALIBRATED`. The barrier version and exact surface digest are bound into the
forecast ID after conformal calibration, so neither a later surface nor later observed path can
rewrite the vintage.

Two hard invariants apply before publication:

1. touch probability is nondecreasing with time and cannot be below terminal-cross probability;
2. at one horizon, a farther same-side barrier cannot be more likely than a nearer barrier.

The session engine maps the broker's captured real strikes onto the surface using monotone
interpolation. It never invents a strike and never extrapolates beyond the modeled `3σ` boundary.
The UI Strike Map and chart annotations call the result **touch probability**. Trade economics
require a fresh quote, Greeks, common `ScenarioSet`, option repricing, costs, and
exit policy.

The sidecar observes the actual intrahorizon stream for every published standardized barrier and
emits immutable `touched` plus `firstTouchSeconds` labels when each horizon matures. The bounded
learning compiler normalizes these into schema-V4 `barrier_examples`, explicitly records the
feature cutoff, censor time, event-observed flag, first-touch time, and modeled median touch time, caps every
`horizon × side × distance` bucket at 2,000 observations and the total at 100,000, and rebuilds
modeled-versus-realized touch rates and Brier skill. It also trains a bounded nonparametric
discrete-time hazard challenger over the dedicated time grid. The artifact is
`TASTYCAST_EMPIRICAL_DISCRETE_HAZARD_V1`, carries its database digest and training cutoff, and can
attach only to a forecast on a later trading date. The analytical values remain the control;
challenger cumulative-touch and conditional-touch-time values are separate shadow evidence and
receive no execution or pruning authority. Raw daily market journals remain transient.

Schema V4 also retains the challenger probability, challenger median touch time, challenger model
version, and authority beside the analytical control for every matured barrier. After each completed
session, the compiler rebuilds a bounded `strike-model-evidence.json` report. It compares control and
challenger overall and by distance, horizon, side, regime, symbol, and DST-aware market-session
phase; reports Brier Skill Score, grid-macro Brier, time-integrated Brier, and touch-time MAE; and
estimates false-touch pruning and avoided scenario work. Each segmented comparison is labeled
`INSUFFICIENT`, `WARMING`, or `REVIEWABLE` from its unique evidence-day count. Confidence intervals
use a deterministic 2,000-replicate trading-day block bootstrap,
so correlated barriers from one session are not treated as independent evidence. Ten evidence days,
at least 3% skill, a negative upper 95% Brier-delta bound, and non-degraded touch-time error make the
challenger eligible only for calibration review. The report carries `NO_PROMOTION_AUTHORITY` and
cannot create an activation artifact.

Compatibility calibration uses sample-count-weighted PAVA rather than sequential clipping. It
alternates the two required monotone projections—probability decreases with distance and increases
with horizon—and evaluates the fitted surface on the chronologically later holdout dates. Reports
include analytical and calibrated Brier score, discrete integrated Brier score, touch-time MAE,
false-prune evidence, rejected positive-EV rate, and estimated evaluations saved. An activation
cannot pass without a chronological holdout. SOFT requires at least 3% Brier skill and HARD 5%; in
both cases the trading-day-block-bootstrap upper 95% Brier-delta bound must be below zero. Merely
matching the analytical point estimate cannot qualify.

Current one-second normalized observations can miss an intrasecond excursion. Therefore V3.0
labels are observation-stream touches, not tick-perfect exchange high/low truth. Trade/high-frequency
barrier labeling and first-before-opposite-barrier models remain open work and cannot be inferred by
the browser.

### 10.2 Forecast acceptance and archetype

[`tastycast/src/lib.rs`](tastycast/src/lib.rs) implements the versioned
`TASTYCAST_FORECAST_ACCEPTANCE_V1` gate. This is a pure underlying-forecast decision made before
option quotes, Greeks, strikes, premiums, or structure rankings are considered. It selects the
five-minute horizon and records one immutable `ForecastAcceptance` containing:

```text
acceptance_id
forecast_id
horizon_seconds
policy_version
disposition
authority
research_eligible
strike_gate_eligible
forecast_archetype
overall_score
minimum_score
component_scores
reason_codes
```

The disposition remains compatible with the existing acceptance contract, while authority is now
explicitly separated into `RESEARCH_ACCEPTED_UNCALIBRATED`, `CALIBRATED_FORECAST_ACCEPTED`,
`STRIKE_GATE_ELIGIBLE`, or `ABSTAIN`. Interval calibration alone never promotes direction
probability. `STRIKE_GATE_ELIGIBLE` is projected only when an accepted parent forecast is paired
with a currently valid qualified HARD compatibility activation; otherwise the research path may
continue but hard pruning remains unavailable.

The V1 score is deliberately decomposable rather than magical:

```text
25% direction edge
25% calibration state / interval-coverage quality
20% model consensus
15% regime confidence
15% source-data quality
```

Acceptance requires an overall score of at least 60%, `HIGH` or `MEDIUM` forecast quality, at
least 10% normalized direction edge, 55% model consensus, 45% regime confidence, and source data
no older than five seconds. Low and Abstain add `FORECAST_QUALITY_BELOW_ACCEPTABLE` and abstain.
The three dispositions are `ACCEPTED_CALIBRATED`,
`ACCEPTED_UNCALIBRATED`, and `ABSTAIN`. An uncalibrated acceptance authorizes bounded SIM research
only; it does not claim validated edge. `ACCEPTED_CALIBRATED` is emitted only when the frozen
prior-day direction calibrator has enough matured samples both for the horizon and the selected
probability bin. The compiler retains at most one raw-probability observation per trading day ×
symbol × horizon × bin and fits a weighted monotone map. Same-session outcomes cannot rewrite the
served direction map. If calibration would cross 50% and reverse the raw direction, acceptance
fails closed with `DIRECTION_CALIBRATION_REVERSED_SIGNAL`. Conformal interval evidence never
promotes this disposition on its own; it contributes only interval-coverage quality and adds
`INTERVAL_CALIBRATED_DIRECTION_UNCALIBRATED`. Archetypes are `STRONG_BULLISH`, `MODERATE_BULLISH`,
`NEUTRAL`, `MODERATE_BEARISH`, `STRONG_BEARISH`, or `UNCERTAIN`.

The V1 factor-residual learner continues to collect matured research evidence, but it has no served
forecast authority. Its correlated minute-level bins have not passed a day-block campaign, so it
cannot rewrite served expected return or `probabilityUp`. `rawProbabilityUp` therefore remains the
auditable pre-calibration direction baseline.

The operating invariant is:

```text
TastyCast underlying distribution
            ↓
versioned ForecastAcceptance
            ↓
structureAdvice (family identity, shadow only)
       ┌────┴────┐
       │         │
    ABSTAIN    ACCEPT
       │         │
NONE / no new    ↓
SIM candidate   expression generation
                    ↓
        shared immutable ScenarioSet
                    ↓
      after-cost option distributions
```

An abstention does not delete market, forecast, contract, or research evidence. Contract/scenario
evaluation may continue as an explicit counterfactual control, and existing positions continue to
receive risk/mark/probability maintenance. It only prevents publication of new user-facing
expressions/spreads and prevents the continuous selector from opening a new SIM position. The live
option surface still builds contracts and the ScenarioSet for marks; it skips `generate_spreads`
and `evaluate_spreads` unless the parent forecast is accepted (`HIGH` or `MEDIUM`). Spread
generation uses only the advised family plus its alternate. Spread generation or evaluation errors
leave those contracts attached instead of reverting the symbol to `CHAIN_REFERENCE_ONLY`. Live SIM
option modeling uses `OptionModelPolicy::live_sim` (20s quotes / 900s Greeks, `allow_stale_research`)
because DXLink Greeks are sparse; option stream subscriptions are Quote+Greeks+Summary, with
Summary supplying OI terrain. Scenario exits match live marks: the ordinary −20% stop measures
adverse excursion from the conservative post-fill liquidation baseline, requires two consecutive
marks, and has no 90-second delay; an absolute −40% total after-cost circuit breaker remains.
Profit-target cash remains capped at max profit
(`target30_stop20_entry_ref_abs40_confirm2_v2`). `consider()` ranks target-vs-stop instead of hard-rejecting
when P(target) is not strictly greater than P(stop); EV, RoR, family, and teacher floors still
gate new SIM entries. Missing directional event evidence does not skip spread evaluation. This is
how the system can later compare forecast-aligned trades with rejected/counterfactual populations
without allowing the control population to become execution authority.

Every newly published `strategyOpportunity` and `spread` carries the exact
`forecastAcceptanceId` that authorized it plus its `scenarioSetId`; the parent forecast ID is held
by the acceptance record. Offline candidate tools stamp
`RESEARCH_CONTROL_NO_ACCEPTED_FORECAST` instead of impersonating operating acceptance. The browser
recomputes the documented weighted total only as a contract-integrity check; it never decides
acceptance. Missing, mismatched, or abstained authority yields zero displayed expressions and zero
displayed spreads.

After acceptance, the session engine attaches `structureAdvice`
([`tastycast/src/structure_advice.rs`](tastycast/src/structure_advice.rs), policy
`TASTYCAST_STRUCTURE_ADVICE_V3_MAGAZINE_STAGING`). This is a **structure identity**, not a price and
not a SIM selector. It names a family before ignition so legacy Run confirmation cannot delay
construction. Run evidence remains attached as cached confirmation context; `consider()`, forecast
acceptance, option economics, risk, and fire gates retain authority.

| Archetype (accepted) | `advisedKind` | Alternate |
|---|---|---|
| `STRONG_BULLISH` / `MODERATE_BULLISH` | `BULL_PUT_CREDIT` | `BULL_CALL_DEBIT` |
| `STRONG_BEARISH` / `MODERATE_BEARISH` | `BEAR_CALL_CREDIT` | `BEAR_PUT_DEBIT` |
| `NEUTRAL` / `UNCERTAIN` / `ABSTAIN` | `NONE` | none |

`gate` is `EXPRESSIONS_OPEN` only when the forecast is accepted; otherwise `EXPRESSIONS_CLOSED` and
`advisedKind` must be `NONE`. The adapter rejects a tradable kind while the gate is closed.
Authority is `SHADOW_STRUCTURE_ADVICE_NO_EXECUTION_AUTHORITY`. A strike-map disagreement with
direction adds `FORECAST_STRIKE_MAP_DISAGREES` and does not flip the family. Optional `v4Notes`
from A4 competing-risk and A5 IV are research text; they cannot change `advisedKind`, prune, or
open LIVE. The Decision rail always renders this card when present. Expressions prefer an existing
row of the advised family and otherwise keep `BEST_BALANCED`. The browser never computes path probabilities or EV
from advice.

V1 forecasts terminal direction and quantile destination. The sidecar labels realized
touch-first, MFE/MAE, source-cross, and volatility outcomes after maturity, but it does not yet
forecast those targets. Authoritative path-event probabilities and joint price/IV forecasts are
therefore not inputs to this gate.

### 10.3 Forecast compatibility lifecycle

[`options/src/compatibility.rs`](options/src/compatibility.rs) implements three independently
versioned policies: `TASTYCAST_FORECAST_COMPATIBILITY_SHADOW_V1`,
`TASTYCAST_FORECAST_COMPATIBILITY_SOFT_V1`, and
`TASTYCAST_FORECAST_COMPATIBILITY_HARD_V1`. All use only the causal TastyCast first-passage surface
attached to the same forecast and snapshot. Policy authority cannot be selected from a runtime
flag: SOFT or HARD requires a valid, unexpired `ForecastCompatibilityActivation` produced by the
qualifier.

```text
accepted TastyCast forecast
            ↓
real broker contracts + cheap vertical generation
            ↓
forecast compatibility SHADOW observation
            ↓
all candidates continue unchanged
            ↓
shared ScenarioSet evaluation → ranking → bounded SIM selector
```

After chronological qualification, the same placement supports two controlled promotions:

```text
SOFT: compatibility → full evaluation/control evidence → qualified rejects excluded from new SIM

HARD: compatibility → qualified rejected spreads stop → retained spreads receive ScenarioSet work
```

Missing, stale, uncalibrated, under-sampled, or out-of-surface evidence is always
`INDETERMINATE` and continues to full evaluation. Existing-position marking and management are
outside this gate. HARD currently claims compute savings only for vertical spreads; it does not
claim to prune long-contract repricing.

Compatibility is payoff-aware rather than a naive strike-reachability cutoff. Long calls, long
puts, and debit verticals use `REACH_ECONOMIC_BREAKEVEN`: higher breakeven-touch probability is a
better fit. Credit verticals use `DEFEND_ECONOMIC_BREAKEVEN`: lower adverse breakeven-touch
probability is a better fit. The short strike is recorded as secondary context. This distinction
preserves the fact that an option can profit before crossing its strike and that a credit spread
may benefit precisely because an adverse strike is unlikely to be touched.

Every observation records:

```text
compatibility_id
forecast_id / snapshot_id / candidate_id
structure_kind / objective
fit / disposition / reason codes
economic-breakeven barrier and optional secondary strike barrier
raw and calibrated touch probability, confidence bounds, normalized distance, horizon,
model and calibration versions
policy version / gate mode / gate eligibility
```

The session engine journals each compatibility population once per symbol and forecast vintage in a
dedicated `forecast-compatibility.t6j`. The learning compiler imports these observations
idempotently, joins them to matured barrier outcomes, and bounds the retained population. It reports
prune rate, remote-barrier/false-prune counterfactuals, rejected positive modeled EV, and estimated
scenario evaluations saved. A separate research-only simulator retains two named lane schemas.
`COMPATIBILITY` samples at most two compatibility-rejected spreads per accepted forecast. The
former `ADMISSION_EXPLORATION` lane sampled candidates blocked by a retired admission metric;
new sampling into that lane is retired under the directional-breakout policy, while retained
outcomes remain readable for historical analysis. `COMPATIBILITY` uses the conservative fill/fee
model and fixed target/stop/time exits and journals completed outcomes to
`compatibility-counterfactuals.t6j` as `COUNTERFACTUAL_RESEARCH_TRADE_OUTCOME`. Their exchange,
manager, limits, counters, and journal are isolated from operating SIM and Daily P&L. The compiler
retains at most 100,000 such outcomes with modeled/stressed EV, return on
risk, liquidity, fill uncertainty, horizon, and regime. These are bounded deterministic samples,
not the complete rejected population.

The compiler publishes `after-cost-edge-shadow.json` from completed admission-exploration outcomes.
It reports global, structure, structure × horizon, and structure × horizon × regime estimates,
shrinks sparse segments toward the global population, and includes a conservative 95% lower edge
bound. `REVIEW_ELIGIBLE` requires at least 100 outcomes across five trading days and a positive
lower bound. The artifact is `SHADOW_ONLY_NO_EXECUTION_AUTHORITY`: it cannot alter
directional-breakout SIM admission or self-promote a setup. Completed trade outcomes
only.

`tasty6-compatibility-qualify` creates the only accepted promotion artifact. SOFT requires at least
five SHADOW days, 1,000 observations, 100 matured proposed rejects, 200 samples per calibration bin,
both sides of the five-minute surface, remote-barrier rate ≤ 2%, and rejected-positive-modeled-EV
rate ≤ 2%. HARD requires at least twenty SOFT days, 5,000 observations, 500 matured rejects, 500
samples per bin, a verified passing SOFT report, remote-barrier rate ≤ 1%, and rejected-positive-EV
rate ≤ 0.5%. SOFT/HARD additionally require 3%/5% Brier skill against the analytical control and a
negative upper 95% trading-day-block-bootstrap delta bound. Calibrated bins use Wilson uncertainty intervals, are projected monotonically by
distance and horizon, forbid extrapolation, and expire after fourteen days.

The daily runner compiles evidence and attempts promotion only after a session. A blocked report
removes its candidate activation; a passing artifact is installed atomically and becomes part of
the engine configuration hash on the next clean start. The current operational mode remains SHADOW
until those real chronological thresholds pass. No software-complete phase is confused with an
empirically qualified model.

### 10.4 Trade qualification sidecar

[`options/src/trade_qualification.rs`](options/src/trade_qualification.rs) implements
`TASTY6_TRADE_QUALIFICATION_SHADOW_V1`. It does not use Greeks to predict the underlying. It starts
with the accepted TastyCast forecast, then verifies whether each proposed structure has the expected
signed Delta/Gamma response and whether its full after-cost ScenarioSet economics remain viable.

```text
accepted forecast + immutable ScenarioSet
                 ↓
candidate exact legs + fresh quote/Greek snapshots
                 ↓
forecast setup / scenario economics / Greek response
execution-cost stress / freshness / reachability
                 ↓
SHADOW_PASS | SHADOW_REJECT | INDETERMINATE
```

Each result carries forecast-acceptance, ScenarioSet, and candidate lineage; net Delta, Gamma,
Theta, and Vega; forecast-direction Greek P&L; cost-stressed EV; decomposed checks; and reason
codes. The engine publishes the complete causal request and result with each opportunity.
[`tasty6-trade-qualification-sidecar`](apps/tasty6-ops/src/bin/tasty6-trade-qualification-sidecar.rs)
independently recomputes those results, reports mismatches, and atomically replaces one bounded
latest-state file per symbol. It consumes only symbols named by the engine's atomic
`active-views.json` manifest and prunes results that leave that roster; leftover files from an older
run cannot become shadow evidence. The regular session runner starts it automatically.

This policy is observational. A shadow rejection cannot block a SIM order, change ranking, or
affect position management. Promotion requires chronological completed-trade evidence showing that
admission improves expectancy, stop frequency, and tail loss under higher modeled costs without
merely overfitting win rate.

### 10.5 Wave Trader challenger

[`wave`](wave) implements a second, explicitly isolated research path:

```text
SCAN → DETECT → FOCUS → ATTACK → MANAGE → LEARN
```

It is not a replacement name for TastyCast. TastyCast remains the served forecasting control and
the source of the existing acceptance/structure path. Wave consumes chronological causal frames,
publishes its own identities and evidence, and may challenge a decision only inside the bounded SIM
research boundary.

The deterministic path contains:

1. 5/15/30/60-second Flow Radar windows over underlying and option participation;
2. point-in-time OI terrain with no hard-coded support, resistance, or magnet authority;
3. abnormal-change `ActionScore`, which allocates attention but cannot authorize a trade;
4. bounded 20-watch / 5-hot / 3-attack focus allocation with open-position pinning;
5. a hysteretic `WaveState` detector with immutable `WaveId` lineage;
6. separate ignition, continuation, and exhaustion/reversal controls;
7. 30/60/120/180/300/600-second competing barrier-race forecasts;
8. deterministic playbook routing and after-cost `RemainingWaveValue`;
9. neutral competition between eligible single-leg and vertical expressions; and
10. risk-first management with a hard 600-second ceiling.

#### 10.5.1 Prebuilt fast-entry path

The earlier attack sequence assembled an option expression only after ignition. For a five-to-ten
minute move that ordering is structurally late, so detection and construction now run on two
independent clocks:

| Clock | Responsibility | Frozen cadence/budget |
|---|---|---|
| Warm | consume prepared causal projections; build option/OI terrain, ScenarioSet, all four vertical families, exact evaluations, static `consider()` preclear, and immutable magazine on a background worker | coalescing publication cadence; never grants freshness beyond each ticket TTL |
| Hot | update 250 ms price/flow buckets, detect a causal range breakout with aligned velocity, update Action Hunter's 20/5/3 focus, enforce one-second new-entry or 500 ms eligible loss-protection persistence, select a prebuilt ticket, and run bounded quote/risk/remaining-move gates | invoked immediately after market/simulation ingestion and before snapshot, mover, prediction, persistence, UI, or fast-entry journal writes |

The warm path retains up to four candidates for each symbol and direction. Every candidate binds the
source snapshot/evaluation, exact contract IDs and quantities, bid/ask timestamps, Greek timestamps,
maximum loss, remaining-move requirement, age-indexed remaining-excursion curve, configuration hash,
and the complete cached static `consider()`
disposition. `arm_candidate` moves a row to `ARMED` only while quote age is at most 5 seconds,
Greeks age at most 330 seconds, and the consider snapshot and ticket are at most 3 seconds old.
Rotten evidence becomes `BLOCKED`; there is no optimistic reuse.

Fast construction is deliberately two-sided even while TastyCast is `ABSTAIN`. Each shelf uses an
explicit direction-conditioned SIM valuation prior: 65% continuation, 25% failed breakout at 65%
of the same model-derived magnitude, and 10% stall. This prior ranks structures; it is not a served
forecast, cannot grant authority, and remains subject to chronological learner qualification.
Ordinary abstention
does not block `ARMED` or `FIRE`; a fresh cached forecast vetoes only a breakout direction that it
strongly opposes. This makes a veto transition a cheap state change rather than a post-ignition
chain and structure rebuild.

The hot actor has no TastyCast, V4, GBDT, TimesFM, chain crawl, Pareto search, or learning compiler.
It emits `FIRE_UP`, `FIRE_DOWN`, or `HOLD` only after price breaks beyond a causal pre-ignition
range with aligned velocity. Noise-normalized breakout strength dominates the score; acceleration,
underlying/option participation, delta flow, and optional IV acceleration confirm it. The trigger
uses 250 ms buckets, one-second persistence, a 500 ms loss-protection reversal persistence, a
500 ms maximum sample gap, and a 500 ms release. A
fire requires a direction-matched live ticket, no hard cached TastyCast opposition, a two-second live quote last-look for every leg,
sufficient remaining excursion and time, first-20%-of-wave entry, no prior fire for the WaveId, and
a bounded dynamic portfolio last-look. Immediate-liquidation return must also exceed the configured
stop by five return-on-risk points; with the compiled −20% stop the derived entry floor is −15%, and
the two values cannot drift independently. The authoritative SIM state then executes the unchanged
`consider()` against the exact candidate; any race fails closed. Fast-entry audit writes are queued
and drained by the publication cycle instead of blocking the market-event path.

Fast fills use the attached canonical Wave `WaveId` and `wave_started_at` when a direction-matched
Wave evaluation is already available, otherwise a deterministic local ignition identity. Every
root fill carries a persisted `TASTY6_ONE_SHOT_LOSS_PROTECTION_V1` chain and starts only when a
fresh opposite-side ticket is available at no more than the root's defined risk. Adverse excursion
from the post-fill liquidation baseline enters watch at −6% and becomes reversal-eligible after two
healthy marks at or below −10%. A confirmed 500 ms opposing breakout then exits the old position
first and may bypass only the 15-minute symbol cooldown for its same-tick replacement. Generation
one consumes the chain's sole reversal and cannot reverse again. A missing or rejected replacement
leaves the book flat. It cannot bypass freshness, economics, `consider()`, loss, capacity,
liquidity, or portfolio-risk gates. The root is `REVERSAL_REQUESTED` after close and submission,
not `REVERSED`; only a confirmed complete
replacement fill advances that state. Rejection, cancellation, or expiry advances it to
`FLATTENED`, consumes the sole attempt, and cannot trigger a retry. The closed root remains retained
until the replacement reaches one of those terminal outcomes, preventing projection cleanup from
losing the chain transition. The canonical start controls the late-entry gate, so a newly observed
local trigger cannot reset an old
wave's age. Risk exits are processed before the hot signal. Cached WaveForecast health additionally
drives continuation collapse, remaining-reward collapse, exhaustion, and reversal exits; trigger
release remains a faster local exit input. A generation-one position closes when root plus child
after-cost P&L reaches +2% of root risk, while ordinary risk exits remain authoritative. The
existing position manager owns the actual
option mark and exit, and the time policy is capped at 600 seconds for all WaveId positions.

Profitability-probability estimation, calibration, storage, ranking, and gating have been removed
from the operating and learning contracts. The authoritative order is breakout direction, ticket
freshness, remaining excursion, positive after-cost economics, and portfolio risk.

This slice accepts an optional separate qualification input. `--fast-wave-activation` accepts only a governed
`FastWaveActivation` whose trigger, magazine, and fire-policy versions are exactly
`FAST_WAVE_DIRECTIONAL_BREAKOUT_TRIGGER_V3_FAST_REVERSAL`, `FAST_WAVE_MAGAZINE_V2`, and `FAST_WAVE_FIRE_V2`. It can be issued only
from a `FastEntryQualificationReport` that separately gates processing latency, early-wave fills,
capture improvement, false fires, MAE, expectancy, and tail loss. With no matching
artifact, the complete hot path runs as bounded `SIM_LEARNING_ACTIVE`; a matching artifact marks
it `QUALIFIED_SIM_ACTIVE`. Both can submit only to SIM and neither grants broker writes.
`<state-dir>/fast-entry.json` exposes the immutable magazine, recent
decisions, Action Hunter focus, armed/staged/blocked counts, worker health, shadow/submission counts,
median raw-crossing-to-qualified time, p95 ingest-to-decision, p99 hot evaluation, and p95
decision-to-submit latency. The same summary is published in the UI control plane;
`fast-entry.t6j` durably records each decision for replay and qualification.

#### 10.5.2 Authoritative why-no-trade trace

The two clocks are observable through `FAST_WAVE_DECISION_TRACE_V1`. This is a diagnostic read
model with no execution authority; it correlates existing focus, magazine, Wave, fire, SIM order,
and position evidence without replacing any of those sources of truth. It is intentionally a set
of parallel lanes rather than one serial state machine:

```text
ATTENTION   DISCOVERED → WATCHED → HOT → ATTACK
WARM        CANDIDATE_BUILT → STAGED → ARMED
WAVE        WAVE_DETECTED → TRIGGERED
                                  warm + trigger → FIRE_ELIGIBLE
EXECUTION                               → SUBMITTED → FILLED
POSITION                                             → MANAGED → CLOSED
```

Every stage is one of `NOT_REACHED`, `WAITING`, `READY`, `PASSED`, `BLOCKED`, or `TERMINAL`.
`WAITING` is not a rejection: quiet action, incomplete one-second persistence, and an in-flight
warm build remain normal waiting states. Every blocker is structured with its lane, stage, class,
observed/required facts, retry condition, source identity, and policy version. A deterministic
precedence selects one primary blocker while retaining the complete reason set; a concrete gate
reason can never be overwritten by `NO_ELIGIBLE_CANDIDATE`.

The trace binds `ActionSnapshotId`, `WaveId`, `MagazineGenerationId`, `StagedCandidateId`,
`ArmedTicketId`, `HotTriggerId`, `FireDecisionId`, `CandidateId`, `OrderId`, and `PositionId` when
available. The backend computes the explanation and next condition. The browser only validates and
renders it. Trigger `HOLD` evidence includes score and current/required persistence, so the cockpit
can distinguish `750 / 1000 ms` from a dead detector. Candidate shelves expose independent quote,
Greek, and consider ages plus all static gate failures.

Trace changes are hashed without publication timestamps and appended as
`FAST_WAVE_DECISION_TRACE` records to `fast-entry.t6j` on the warm publication path. Repeated
unchanged screens do not amplify the journal. Diagnostic audit overflow is visible and does not
delay or authorize a fire; the existing authority-bearing fire audit retains its fail-closed queue.
The cockpit publishes the per-symbol parallel funnel, exact primary blocker, next condition,
candidate shelves, freshness, lineage, and bounded transition history. The projection retains at
most 32 symbols, prioritizing open positions, the primary symbol, and current focus lanes; reducer
history and trigger state are pruned to that same set.

Every `WaveEvaluation` is bound to its frame, snapshot, configuration, model versions, action,
wave, forecast, attack, and authority. A proposed option expression must name real captured
contracts and match an existing session-engine candidate. The integrated gate is an intersection,
not a bypass:

```text
existing spread evaluation
        + Wave action / confirmed state / playbook / continuation
        + remaining opportunity / MAE / barrier race / liquidity
        + unchanged consider() result and portfolio risk checks
        = at most a bounded SIM candidate
```

Without a valid `WaveActivation`, the final line is not reachable and the evidence is display-only.
The activation CLI has no force or manual-bypass flag. It requires an eligible identical-opportunity
chronological qualification report and binds the report digest plus frozen configuration into the
artifact. Even a valid activation can enable only the qualified SIM selection component. Wave
position management is separately promotable and remains subordinate to risk exits; a Wave exit can
force an earlier exit but can never suppress a risk-required exit.

Future observations are accepted only by the replay/post-hoc labeler. It records MFE, MAE,
peak-time, first barrier, false ignition, and option-capture evidence plus a distinct trade-wave
outcome. Horizon and factor are part of every residual key. Residual corrections shift the complete
return distribution rather than independently moving quantiles. Logistic controls and deterministic
GBDT challengers train chronologically with a strictly later holdout. No training or label object
can mutate the original causal evaluation.

Accelerator selection in [`wave/src/inference.rs`](wave/src/inference.rs) requires warmed output
equivalence, a measured benefit, and a valid CPU fallback. CPU output remains authoritative; GPU or
other acceleration cannot affect journals, gates, risk, or execution when equivalence is absent.

The optional OpenAI hosts are outside the deterministic authority chain. Tactical tools expose an
exact read-only allowlist and materialize strict-schema
`SHADOW_ONLY_NO_EXECUTION_AUTHORITY` assessments. Post-session ignition, contract, and exit
analysts receive immutable bounded evidence; their supervisor can propose only a single-component
chronological replay experiment. Both workflows use `store: false` and have no policy, promotion,
risk, position-management, execution, or broker tools.

The session engine accepts optional Wave latest state only after validating symbol, causal time,
freshness, size, identity, and maximum authority. The TypeScript adapter repeats the authority and
shape checks before exposing `waveTrader` to [`WaveTraderPanel.tsx`](ui/src/components/WaveTraderPanel.tsx).
Invalid or missing evidence leaves the TastyCast control unchanged and renders an explicit awaiting
state. The complete command and milestone contract is in
[`docs/wave-trader.md`](docs/wave-trader.md).

---

## 11. Option authority, contract modeling, and spreads

### 11.1 Reference versus modeled evidence

`BOUNDED_OPTION_CHAIN_SELECTED` provides exact broker contract ID, side, strike, and expiration. [`replay/src/projection.rs`](replay/src/projection.rs) publishes these as `optionChain[]`, separate from modeled `contracts[]`.

| Data available | Permitted claim |
|---|---|
| Chain reference | Exact captured IDs and strike levels only. |
| Fresh quote + Greeks + causal prediction | Scenario repricing. |
| Complete fresh surface | Comparable contracts and verticals. |
| Calibrated after-cost evaluation | Research ranking. |
| Validated setup + current gate/risk/health | Possible live promotion. |

### 11.2 Evidence-authority ladder

[`core/src/authority.rs`](core/src/authority.rs) defines a monotonic vocabulary for what a piece of option evidence is allowed to claim:

| Level | Meaning | Live-gate use |
|---|---|---|
| `REFERENCE_ONLY` | Contract identity/strike/expiration is known; no current economics claimed. | Forbidden |
| `QUOTE_FRESH` | A current quote is available, but Greek/model requirements are incomplete. | Forbidden |
| `GREEKS_FRESH` | Quote and Greeks pass freshness, but model lineage/evaluation is incomplete. | Forbidden |
| `MODEL_ELIGIBLE` | Inputs satisfy the repricing contract. | Forbidden |
| `SCENARIO_EVALUATED` | A frozen, lineage-valid ScenarioSet produced an after-cost distribution. | Forbidden |
| `CALIBRATED` | Comparable historical outcomes support probability calibration. | Forbidden |
| `VALIDATED` | Frozen chronological validation and promotion policy passed. | Permitted only as one input to the gate |
| `GATE_ELIGIBLE` | Validated evidence also satisfies the current setup/gate eligibility contract. | Still requires current risk, health, ARM, ticket, and gateway checks |

Authority cannot be inferred from the presence of a row in the browser. In particular, a contract with a strike and quote is not automatically `SCENARIO_EVALUATED`, and a scenario-evaluated contract is not automatically safe or valid for live use. Only `VALIDATED` and `GATE_ELIGIBLE` evidence may enter the live gate; neither authorizes an order by itself.

### 11.3 Repricing authority

[`options/src/repricing.rs`](options/src/repricing.rs) marks output fresh, research-only stale, or unavailable. The retained policy uses quote age ≤10 seconds and Greeks age ≤75 seconds. The local market-anchored approximation uses Delta, Gamma, Theta, Vega, underlying move, IV change, elapsed time, slippage, and fees. It is not a full IV-surface/expiration engine.

The historical local `full-stream-checkpoint-20260916/option-model-report.json` selected twelve SPY
contracts but marked all unavailable because Greeks were 174–208 seconds old. Status is
`BLOCKED_UNTRUSTED_OPTION_INPUTS`; the retention-managed report is not a tracked repository file.

### 11.4 Defined-risk optimizer

[`options/src/types.rs`](options/src/types.rs) defines `ScenarioSet` as an immutable first-class object with its own derived ID, prediction/snapshot/symbol lineage, decision and causal generation time, horizon, configuration hash, underlying/volatility/repricing/fill versions, and weighted paths. Every contract and spread compared for one forecast consumes the same frozen set. Evaluation fails if its ID, configuration, lineage, or grid is inconsistent, preventing candidate-specific scenario samples from changing relative rank.

[`options/src/generator.rs`](options/src/generator.rs) generates bull call debit, bull put credit, bear put debit, and bear call credit verticals. A spread is one atomic candidate with same-expiration coherent legs, valid authority/prices/multiplier, and bounded width/risk.

[`options/src/evaluator.rs`](options/src/evaluator.rs) reprices both legs on versioned underlying/IV/time paths, applies costs, and runs path-first target/stop/invalidation/time exits. Evidence includes target/stop/invalidation/time probabilities, max-profit/max-loss mass, expected/median P&L, P05/P25/P50/P75/P95, 5% expected shortfall, max risk/reward, return on risk, liquidity, fill uncertainty, and all policy versions.

[`options/src/ranking.rs`](options/src/ranking.rs) applies hard gates first, preserves rejection reasons, computes Pareto efficiency, and names best-directional-edge, highest-EV, best-risk-efficiency, and balanced candidates. The optimizer returns distributions; ranking policy chooses a view.

### 11.5 UI integration truth

The TypeScript contract in [`ui/src/domain/view.ts`](ui/src/domain/view.ts) supports modeled contracts and spreads. The chart can render one neutral underlying forecast and separate call/put **P&L** fans on a right-side P&L axis.

[`options/src/ui_projection.rs`](options/src/ui_projection.rs) projects paired calls/puts from one frozen ScenarioSet. It calculates expected P&L/return, target-before-stop probability, weighted P10/P25/P50/P75/P90 paths, quote/Greek ages, authority, versions, and breakeven. It rejects research-only stale input.

[`apps/tasty6-option-model/src/main.rs`](apps/tasty6-option-model/src/main.rs) can emit this strict contract projection, and [`apps/tasty6-replay/src/main.rs`](apps/tasty6-replay/src/main.rs) attaches it only when prediction and snapshot lineage exactly match the selected UI forecast. The complete simulation pipeline wires both outputs.

The continuous [`tasty6-session-engine`](apps/tasty6-ops/src/bin/tasty6-session-engine.rs) now owns a
bounded read-only live option bridge. It retains at most 96 causal quote and Greek observations per
currently subscribed contract, releases state on `UNSUBSCRIBED`, and selects only observations whose
receive and source times are at or before the immutable TastyCast decision. The existing strict
10-second quote and 75-second Greek policies still apply. A qualifying frame converts the shared
TastyCast P10/P25/P50/P75/P90 paths into one immutable twenty-stratum ScenarioSet, reprices every eligible
contract with conservative bid/ask, one-cent slippage, fees, Delta/Gamma/Theta, and publishes paired
`SCENARIO_EVALUATED_UNCALIBRATED` contracts. Every contract in the pair names the same prediction,
snapshot, and ScenarioSet. `pnlForecast[]` is dimensionless return on entry debit for the UI right
percentage axis; expected P&L remains dollars.

[`options/src/strategy_projection.rs`](options/src/strategy_projection.rs) now creates the
read-only `strategyOpportunities[]` projection. It combines long-call/long-put contract evidence
with bull-call debit, bull-put credit, bear-put debit, and bear-call credit evaluations generated
from the **same** immutable ScenarioSet. Each record carries a stable `strategyKey`, a
ScenarioSet-specific `opportunityId`, the authorizing `forecastAcceptanceId`, exact legs,
target/stop probabilities when available, EV, EV/max-risk, tail evidence when available, maximum
risk/reward, liquidity, fill uncertainty, authority, and the versioned
`strategy_opportunity_balanced_v1` ranking policy. The balanced score is an explicit normalized
mixture of EV, directional edge, return on risk, and liquidity. It is a display
ranking, not setup validation or order authority.

The live session engine may evaluate bounded vertical candidates directly from the same fresh
quotes, Greeks, exit policy, and ScenarioSet used for `contracts[]`, but it publishes new
`strategyOpportunities[]` and `spreads[]` only when the parent forecast is accepted. Each published
row carries the same acceptance ID. Nullable calibration fields remain `null`, authority is
`SCENARIO_EVALUATED`. Forecast rejection therefore
stops expression publication and new SIM selection without destroying counterfactual research
evidence or weakening position management.

[`ui/src/components/SpreadLab.tsx`](ui/src/components/SpreadLab.tsx) is a **viewer** of those
published two-leg rows. It can show both legs, directional edge, EV, return on risk,
target/stop, payoff-zone mass, and ranking tags. It cannot generate spreads, estimate missing
economics, or place an order. When `spreads[]` is empty it displays the producer availability
string (`NO_FRESH_SCENARIO_EVALUATION`, `FORECAST_ABSTAINED`, and similar) rather than a synthetic
optimizer. Generation of the four families in [`options/src/generator.rs`](options/src/generator.rs)
is forecast-blind; direction is applied later at SIM `consider()`, not in the browser. Live
operating rows are uncalibrated unless a separate calibration artifact is attached. Ranking remains
a view, not setup validation.

A corrected release-binary production-journal smoke produced twelve contracts each for COST, HOOD,
NFLX, and NVDA from real source-timed quotes/Greeks; each symbol had exactly one shared ScenarioSet.
Observed quote ages were 0–4 seconds and Greek ages were 3–36 seconds. The returned fan quantiles
were dimensionless after-cost returns (for example, the sampled P10/P90 values were approximately
`-20.91%/+5.33%` for one HOOD call), not mislabeled dollars. This proves the read-only bridge, not
predictive edge or current eligibility. The current default SPY operating projection still has
twelve captured reference contracts and no rich contracts because SPY was released from the
rotating mover option roster and its Greeks are stale. It therefore remains correctly
reference-only. No synthetic contract is inserted and evidence is never joined merely by ticker.

### 11.6 Future structural analytics

The research path now implements raw-SVI surface evidence plus OI-conditioned gamma, vanna, charm,
and regime estimates with explicit lineage and confidence. It remains separate from the
authoritative directional option repricer and has no order authority. SSVI, direct dealer
inventory, gamma flip, max pain, and a qualified full-surface probability-of-touch model remain
future work. No structural estimate may be displayed as authoritative execution evidence until its
point-in-time population and qualification are complete.

---

## 12. Simulated exchange

[`simulation/src/lib.rs`](simulation/src/lib.rs) is an explicit exchange simulator, not midpoint bookkeeping. Requests reference the candidate, prediction, mover, snapshot, execution attempt, quantity, multiplier, limit, TIF, legs, fill policy, and cost policy.

```text
CREATED → SUBMITTED → ACKNOWLEDGED → PARTIALLY_FILLED → FILLED
              ├─────→ REJECTED
              ├─────→ CANCEL_PENDING → CANCELLED
              └─────→ EXPIRED
```

It models buy-at-ask plus slippage, sell-at-bid minus slippage, side-aware limits, acknowledgement/fill latency, quote freshness/movement, missing legs, displayed-size participation, partial fills, commissions, fixed fees, rejects, cancels, and TIF. Vertical legs remain atomic at the spread level. Every transition is journaled and reconstructable.

`tasty6-sim-exchange` can consume replay or a growing real normalized journal. “Real” identifies market-data origin; execution is still simulated and has no broker authority.

Simulator improvement is governed: preserve live/twin evidence, run an offline experiment, issue a new fill-policy version, replay/validate, then use it prospectively. Never silently change historical fills.

---

## 13. Position management

[`positions/src/lib.rs`](positions/src/lib.rs) converts complete fills into lineage-complete managed positions. Position identity includes source, symbol, legs, quantity, entry cash flow, max loss, prediction/candidate/mover/snapshot, fill IDs, policy, and status.

Every newly produced `PositionUpdate` carries the exact immutable `PositionPolicy` that was applied.
The replay position manager coalesces updates into five-second buckets and retains at most 120
updates per position before writing the immutable output journal. This gives the operating view up
to ten minutes of causal mark/P&L/underlying history without persisting market ticks or an unbounded
HOLD stream. The UI projector repeats that cap and never derives a missing target, stop, or deadline
from a policy name; it publishes those values only from the attached policy snapshot.

Exit precedence is:

1. portfolio risk;
2. stop loss;
3. signal invalidation;
4. profit target;
5. expiration risk;
6. time exit;
7. hold.

Stale, disconnected, unavailable, future, or over-age marks produce `MANAGEMENT_BLOCKED`; they do not invent a fill. SIM exits close automatically at the conservative mark. LIVE exits become `EXIT_PENDING` with `PROPOSE_LIVE_EXIT_REQUIRES_ARM`; the position component cannot route them.

Open-position symbols pin the mover roster. Broker positions imported by the gateway are `OPEN_UNMANAGED` / `MANAGEMENT_BLOCKED` until lineage and an exit policy are assigned.

---

## 14. Candidate ledger, research, and validation

[`platform/src/lib.rs`](platform/src/lib.rs) defines seven populations: declared prediction, candidate generated, simulation selected, rejected/abstained/expired, gate eligible, would-be live, and live. The ledger starts when predictions/candidates exist, not after a winner is selected.

Reports calculate observations, completed trades, wins/losses, win rate, average win/loss, after-cost expectancy, standard error/95% interval, P05/P25/median/P75/P95, expected shortfall, total P&L, maximum drawdown, defined risk/return, slippage, and fees. Only closed positions count as completed trades.

The retained compact checkpoint has 21,339 observations: 2,727 declared predictions, 8,622 candidates, 1,368 simulation selections, and 8,622 rejected/abstained/expired rows. Its 191 completed simulations all lost after modeled costs, with about `-$10.54` expectancy and `-$2,013.40` total P&L. That is evidence against promotion, not a system error.

A `ValidatedSetup` is deployment authority, not the learner. It contains immutable setup/model/feature/playbook/mover/horizon/policy versions; code/config identity; training cutoff; validation and chronological-holdout hashes; evidence bundle; sample size; expectancy interval; regime stability; calibration error; cost-stressed expectancy; multiple-testing method; approval provenance; and effective/review/expiry/retirement lifecycle.

Promotion policy is frozen before final holdout. Registry publication/review/expiry/retirement is append-only. There is currently no active promoted setup.

---

## 15. Shadow gate and selective live slice

The gate combines exact setup/candidate/prediction identity with signal expiry, confidence, expected after-cost return, quote age, liquidity, spread width, contract validity, max loss/risk budget, position/total/concentration/correlated exposure, position/frequency/daily-loss limits, and feed/journal/clock/risk/broker/kill-switch health.

It emits a stable `GateDecision` and all reason codes:

- expired signal → `EXPIRED`;
- unhealthy/invalid infrastructure → `ABSTAINED`;
- policy or risk mismatch → `REJECTED`;
- no reasons and active validated setup → `PROMOTED`.

`tasty6-shadow-gate` records what would happen without routing. Promotion is necessary for live execution but never sufficient.

---

## 16. Live execution security boundary

### 16.1 Permission isolation

[`core/src/permissions.rs`](core/src/permissions.rs) defines `REPLAY`, `RESEARCH`, `SIMULATION`, `SHADOW`, `LIVE_CONFIRMED`, and `LIVE_AUTOMATED`. Non-live modes cannot receive `SubmitBrokerOrder`. Shadow may evaluate gates/read broker state but cannot submit. Any broker-write mode must include the ARM requirement.

### 16.2 Exact ARM safeguard

[`core/src/live_arm.rs`](core/src/live_arm.rs) requires the exact case-sensitive phrase `Trade-`. It creates an in-memory lease bound to session, gate decision, and SHA-256 order fingerprint. Default TTL is 120 seconds; allowed TTL is 1–300 seconds. It is single-use and revoked by expiry, mismatch, health/kill-switch failure, or operator action.

Typing the phrase does not submit an order. It only satisfies one authorization layer.

### 16.3 Final gateway chain

[`tasty6-live-gateway.rs`](apps/tasty6-ops/src/bin/tasty6-live-gateway.rs) requires:

```text
PROMOTED gate + active validated setup
+ defined-risk quantity-bounded order intent
+ fresh exact broker reconciliation
+ healthy feed/risk/broker + inactive kill switch
+ expiring operational approval for exact fingerprint
+ Trade- ARM lease for exact fingerprint
+ final ticket confirmation
+ broker dry-run + independent RiskApproval
+ unique external submission-attempt ID
→ exactly one submission attempt
```

Production also requires `--enable-broker-write` and exact phrase `PRODUCTION CAPITAL`. An uncertain submission is never automatically retried; it must be reconciled by external identifier. A pre-live simulation twin is seeded before routing, and audit rows are append-only.

The tastytrade broker adapter independently validates both dry-run and submit bodies as one complex two-leg equity-option order: exactly one buy-to-open leg and one sell-to-open leg, distinct symbols, equal nonzero quantity, and no nested leg-by-leg order container. There is no live fallback that submits the legs separately.

The current published app states `brokerWriteCapability: NONE`, `gatewayState: UNAVAILABLE`, and no gate/order fingerprint. The ARM HTTP service exposes lease issue/revoke/health and explicitly no submission endpoint. The actual broker submission is a separate CLI path. No current validated setup or live submission exists. Automation remains off.

---

## 17. Browser UI and projection contract

The React 19 / TypeScript / Vite UI lives in [`ui`](ui). [`authoritativeAdapter.ts`](ui/src/adapters/authoritativeAdapter.ts) validates both initial REST JSON and streamed updates and fails closed; there is no production fixture fallback. Complete modeled option pairs are valid with the replay publisher's `AVAILABLE` status or the continuous session engine's more precise `SCENARIO_EVALUATED_UNCALIBRATED` status; their per-contract authority and shared ScenarioSet lineage remain independently validated. [`App.tsx`](ui/src/app/App.tsx) loads `/projection-api/view`, then subscribes to `/projection-api/stream`; both routes accept the same symbol and context query. [`DailyPnlDialog.tsx`](ui/src/components/DailyPnlDialog.tsx) projects the validated portfolio-wide research ledger from the decision rail, keeping realized P&L and authoritative open mark-to-market separate while exposing every trade's atomic legs, economics, management evidence, and causal lineage. [`tasty6-projection-server`](apps/tasty6-ops/src/bin/tasty6-projection-server.rs) checks the selected projection every 250 ms, SHA-256 coalesces unchanged state, and emits changed runtime-validatable JSON through SSE. The server resolves the compatibility file `replay-view.json` or a manifest-authorized `views/<SYMBOL>.json` internally.

The projection server's GET/SSE data plane is read-only and path bounded. Symbols cannot escape `ui/public/views`, and a
file is not selectable merely because it exists: its symbol, snapshot ID, and decision timestamp
must exactly match the current atomic `active-views.json` entry. Cross-origin projection URLs are
rejected by the browser, and Normal/Extended, SIM/LIVE, or PROD/CERT requests receive data only when
the projection itself echoes the exact context. A mismatched request receives `409 requested
operating context is not active`; the browser then drops the rejected request and resumes following
the active authoritative producer. The complete base projection owns portfolio-wide movers, open
positions, and research once; compact per-symbol files contain local chart/forecast/option evidence,
and the server merges shared fields (`movers`, `positions`, `research`, optional `controlPlane`,
optional `discoveryUniverse`) and derives current per-symbol freshness before runtime
validation and delivery. `tastycast`, `structureAdvice`, `v4ForecastCenter`, `waveTrader`, and
`waveChart` stay
on the symbol-local projection. A stale symbol loses option/spread evidence and cannot appear
simulation active. This server transports analytical authority; it does not create forecasts,
trades, or run prediction models.

An optional, separately configured loopback POST endpoint is the SIM operator ingress. It does not
mutate a projection or contact a broker. It accepts only a bounded command vocabulary, confirms the
active projection advertises `AUDITED_SIM_OPERATIONS`, binds the request to the current engine run
ID, requires a human reason, and atomically places the command in a mode-0700 inbox. The session
engine independently revalidates schema, run identity, reason, and five-minute freshness before it
can pause/resume new SIM entries, cancel an unfilled SIM order, force-close an open SIM position
from a healthy authoritative mark, or apply a session-scoped SIM overlay. Every valid or rejected command becomes an immutable
`SIM_OPERATOR_COMMAND` event and a processed receipt. These commands cannot change the compiled
policy bundle, arm LIVE, submit broker orders, or grant broker-write. They may apply a
session-scoped SIM overlay inside published numeric bounds (`SET_SIM_OVERLAY` /
`CLEAR_SIM_OVERLAY`). Caps cannot exceed the compiled default. The overlay may also set
forecast-trade knobs for new fills only (ranking weights that sum to 1, hold floor/ceiling,
invalidation marks, invalidation grace, profit target, and stop). Forecast invalidation does not
count marks for the first 90 seconds after fill so a flickering ACCEPT/ABSTAIN cannot dump the
trade; stop and target still apply immediately. The overlay dies on restart. Open
positions keep the exit policy they were filled under. The Forecast search button opens a proposal dialog on **published** TastyCast and strategy
opportunities for that symbol. Percentages are display-only. Approve posts `SUBMIT_SIM_CANDIDATE`
with the candidate id; the engine applies the same `consider()` gates and does not invent a
forecast. Discovery names without a session view stay fail-closed. The continuous selector is
unchanged. The same inbox may also record or retract
durable SIM teacher lessons (`RECORD_LESSON` / `RETRACT_LESSON`, `TASTY6_SIM_TEACHER_V1`). The
engine does not interpret natural language; an operator or agent translates intent into a closed
lesson vocabulary. Avoid and prefer are hard filters when a match exists. Seek kinds
(`SEEK_STRUCTURE`, `SEEK_SYMBOL`) only rank-boost already eligible candidates. Min kinds
(`MIN_TARGET_EDGE`) tighten directional floors and cannot loosen compiled gates.
Lessons apply to new `consider()` only and persist in `sim-teacher-lessons.json` until retracted.
Restart remains a supervisor action,
not a browser command.

When deliberately launched, `tasty6-session-engine` is the producer behind this transport. It writes each view through `.partial` plus atomic rename, marks current fresh data `HYBRID_READ_ONLY`, degrades data older than 30 seconds to `STALE`, and always publishes SIM/PROD with broker-write `NONE`. The file remains named `replay-view.json` for compatibility with the established transport contract even when its embedded provenance is live read-only; consumers must trust the embedded authority, not the filename.

Data states are `REPLAY`, `HYBRID_READ_ONLY`, `LIVE_HEALTHY`, `STALE`, and `UNAVAILABLE`. A projection is a read model, never the authoritative journal or broker record.

The UI contains authority/context controls, an independent `SIM ENGINE ACTIVE` / `SIM EVIDENCE REPLAY` / `SIM ENGINE OFFLINE` capability badge, ARM control, selected symbol with ticker search and Forecast, top/bottom movers, forecast metrics, Wave Chart V2, workspace dock, Spread Lab, SIM/LIVE position monitor, and research dashboard. The independent badge prevents a selected `SIM` venue from being mistaken for a connected simulated-order loop.

`waveChart` is the versioned `WAVE_CHART_V2` browser contract. The session engine—not React—joins
the four exact 60/300/900/1800-second TastyCast paths, causal price history, observed one-second
trade-volume buckets, optional Wave state/remaining excursion/peak timing, exact Wave barrier
races, nearest OI clusters, and the highest-ranked published matching strategy. The contract fixes
5m as the default and 600 seconds as the maximum Wave hold. React only selects one published
horizon and maps those values to pixels. Future volume is never projected. Missing or malformed
Wave Chart evidence cannot be reconstructed in the browser: current projections open the Wave
mode, while older projections retain their authoritative Option view and show a stand-down message
if the operator explicitly selects Wave.

The primary chart has three modes. **Wave** shows the actual/forecast split, P25–P75 and P10–P90
bands, real volume only on the observed side, target/adverse levels, expected peak/trough, faint OI
terrain, barrier-race probabilities, lifecycle, and the selected attack card. **Option** retains the
selected contract/position P&L overlays. **Research** retains the underlying distribution chart
without implying that option paths or Wave execution authority exist. The 1m and 5m buttons are
ignition/primary trading views; 15m and 30m are visibly context-only.

Workspace dock tabs, in order: Overview (served TastyCast ensemble and analytical strike map),
Models (served ensemble members plus optional V4 Forecast Center), Wave (optional validated Wave
challenger evidence), Expressions
(`strategyOpportunities[]`, forecast-gated), Spreads (Spread Lab, forecast-gated), Positions,
Pairs, Research, Operations. All tab panels remain mounted; `hidden` only conceals them. Overview
never renders V4 challenger P(touch) as operator truth.

[`TickerSearch`](ui/src/components/TickerSearch.tsx) searches the published `discoveryUniverse`
(allowlisted optionable names, 1–500 unique tickers) plus movers and open positions. Forecast pins
`?symbol=` against the projection API. A 404 may fall back to a same-origin recorded
`/views/<SYMBOL>.json`; the UI labels that as a recorded forecast and does not invent one. Names
outside the universe are rejected.

[`ForecastModels`](ui/src/components/ForecastModels.tsx) lists every published ensemble member
(PRIOR through TEMPORAL) with status, weight, and P↑ by horizon. Unavailable members stay
unavailable. V4 A0–A5 appear only when `v4ForecastCenter` is attached.

[`WaveTraderPanel`](ui/src/components/WaveTraderPanel.tsx) renders only validated `waveTrader`
evidence: action score, focus tier, immutable WaveId and state, barrier race, attack/gate result,
remaining value, and management posture. It labels the authority and never converts a Wave score
into an order. Missing evidence produces `Wave Trader awaiting causal evidence`; malformed,
future-dated, mismatched-symbol, or excess-authority evidence rejects the projection.

The Decision rail always shows the served forecast. When `structureAdvice` is present it adds a
Structure card (advised family or `NONE`, V1 open/closed, analytical touch up/down, optional V4
research notes). An empty expression inspector says **Forecast said none** when advice is `NONE`,
and **Awaiting option authority** when quotes/ScenarioSet are missing.

Chart actual history is downsampled to at most 320 path points for SVG (first and last samples
kept). The dock may use a deferred view so a 4 Hz live projection does not rebuild every hidden
tab on the urgent path. SSE already omits unchanged snapshots by SHA-256. These are presentation
and scheduling choices; they do not relax the adapter.

The continuous research projection now publishes an authoritative filled-trade ledger and matching
cross-session population metrics. Closed trades are atomically retained in the bounded shared
`data/operations/research-trade-ledger.json` archive (schema-versioned, 50,000-trade / 64-MiB hard
limits); a new session loads that archive and merges it by immutable trade ID with today's open and
closed positions. `trades[]` and the leading completed-trade population therefore describe the same
cross-session evidence set. Each trade carries its symbol, vertical legs,
entry/exit timestamps and cash flows, realized or current marked P&L, outcome/exit trigger,
directional path state, defined risk, fees, policy, and prediction/candidate lineage. New rows also
carry entry and exit fees separately, modeled entry slippage, initial round-trip spread cost,
closing spread cost, entry-liquidation P&L/RoR, and the governing stop. The research projection
aggregates realized P&L by exit cause and by initial-friction band, with explicit available/missing
coverage counts so pre-instrumentation history is never backfilled by assumption. Server-computed
`daily_summaries[]` groups those records by trading date and publishes filled/completed/open counts,
wins/losses, win rate, realized P&L, expectancy, drawdown, and fees. The runtime adapter verifies
ledger counts and daily realized P&L against the trade records before the UI accepts the projection;
the Research tab renders the session aggregate first and an expandable date-by-date trade audit
below it. Headline completed-trade metrics use this same durable merged population rather than
process-local counters, so restarts cannot make the aggregate disagree with the trade list. The
browser formats and groups accepted evidence but never reconstructs trade economics.

The same Research tab renders the bounded V3.1.1 strike-model campaign report when available. Its
head-to-head table shows analytical versus learned-hazard Brier score, skill, day-block confidence
interval, and touch-time error, plus grid-macro/time-integrated summaries, pruning/compute
counterfactuals, and shadow hierarchy-score buckets against realized expectancy. Every hierarchy
bucket is explicitly labeled `CONDITIONAL_ON_SIM_SELECTION`. The adapter requires the report's exact schema, bounded
numeric fields, and `NO_PROMOTION_AUTHORITY`; malformed evidence fails the complete projection
contract rather than being partially displayed.

Normal session retention is runtime-root based, not date-based. After the transient normalized bus
verifies, online learning has compacted, and allowlisted safety evidence has copied successfully,
the runner deletes the exact tmpfs session tree. It preserves changed compact learner state, small
status/performance summaries, and nonempty safety journals; it does not preserve raw/normalized
market history, forecast/outcome journals, logs, caches, copied views, or raw motion outcomes.
Legacy disk-backed sessions remain subject to exact-child, symlink-refusing, marker-verified
maintenance through the explicit backlog tool. Promoted golden sessions remain separately
protected.

The operating shell uses a two-theme palette. The first visit follows the operating-system
preference; Light or Dark can then be selected from the header, is stored locally, and survives
reloads. Dark mode is a near-black telemetry field (`#050505` background, graphite surfaces,
`#F3F3F3` data, `#8D8D8D` secondary). Orange is reserved for STALE/warning and the T6 mark; green
for healthy/up; red for LIVE lock, disconnected, and adverse evidence. Light mode remains
tokenized around `#F4F5F7` / `#FFFFFF` / `#0F172A`. Theme state is a presentation preference only
and never changes the projection request, authority, model, SIM policy, or broker capability. The
type floor for shell, TastyCast, Models, and dock labels is 10px; UI copy is 12px. The workspace
dock content height is `min(48vh, 560px)` so Overview and Models are readable rooms rather than a
clipped drawer.

The desktop workspace is chart-first. The market header owns the single summary display of the
authoritative underlying price; the chart retains its necessary `NOW` marker, but the overview does
not repeat the price as another metric card. [`PredictiveChart.tsx`](ui/src/components/PredictiveChart.tsx)
is the first analytical panel. [`WorkspaceDock.tsx`](ui/src/components/WorkspaceDock.tsx) places
`Overview`, `Models`, `Wave`, `Expressions`, `Spreads`, `Positions`, `Pairs`, `Research`, and
`Operations` in one keyboard-accessible
tabbed dock directly below the graph. All panels remain mounted so their local operator selections
survive tab changes, while only the selected panel is exposed. The dock has bounded internal
scrolling for large tables; it does not make every analytical panel consume page height at once.
The mover rail scrolls independently on desktop and returns to normal document flow at responsive
breakpoints.

The Operations tab is the consolidated control-plane view. It shows the active versioned policy
bundle and hash, engine/recovery/performance state, entry-pause state, SIM risk ceilings, the
forecast-to-fill decision funnel, rejection counts, pending orders, current-evidence policy
counterfactuals, and forecast-aware management dispositions. Forecast-decay/invalidation remains
SHADOW and cannot exit a position until chronological evidence qualifies a new versioned position
policy. The only state-changing controls are the audited SIM commands above. Analytical controls
remain inspection-only: `View session`, `View book`, `Evidence`, symbol, strike pair, price/history
zoom, strategy lens, and Analysis Horizon do not reconfigure the engine.

The compact market header presents symbol/session phase, P(up), P50, the 80% interval, regime, one
authoritative price, and strike-pair controls without repeating the same market price in metric
cards. [`SessionStrip.tsx`](ui/src/components/SessionStrip.tsx) summarizes only published position
counts, marked P&L, visible defined risk, and attention states. It promotes exit-required,
management-blocked, stale, or disconnected evidence above normal status and does not synthesize a
portfolio value when marks or risk are missing.

[`DecisionRail.tsx`](ui/src/components/DecisionRail.tsx) is the persistent right-side decision
inspector. It keeps the current forecast, selected strategy, selected call/put pair, or selected
open position visible while the lower dock changes tabs. Open-position evidence has priority,
followed by an explicitly selected strategy and then the selected comparison pair. It exposes only
published EV/risk/Greeks/freshness fields and permanently states the read-only/no-broker-write
boundary. Below 1,250 px the rail moves under the chart; below 640 px it becomes one column. The
primary chart therefore remains wider than supporting intelligence on workstation displays while
all controls remain usable at tablet and phone widths.

### Strategy Opportunities ribbon

[`StrategyRibbon.tsx`](ui/src/components/StrategyRibbon.tsx) is available in the `Expressions` dock
tab immediately below the chart. It never prices a strategy or computes path events in the browser. It renders only
validated `strategyOpportunities[]` records and fails closed with an explicit unavailable state
when the forecast gate is missing/abstained or fresh quote/Greek/ScenarioSet authority is absent.

[`ForecastAcceptanceBar.tsx`](ui/src/components/ForecastAcceptanceBar.tsx) is the explicit second
stage between the chart and the analytical dock. It shows accepted versus abstained disposition,
forecast archetype, total/required score, all five components, and reason codes. A missing gate is
not treated as legacy permission: expression and spread counts become zero. The runtime adapter
checks the weighted total and, for V1 producer payloads, requires every published expression and
spread to reference the same acceptance ID.

The ribbon exposes six simultaneous strategy families: long call, long put, bull call debit, bull
put credit, bear put debit, and bear call credit. The operator can select a `BALANCED`, `DIRECTION`, `EV`,
or `RISK` lens; the comparison matrix then displays the best current member of every family under
that metric. Each row shows exact legs, expiration, shadow trade readiness, modeled or calibrated
directional edge, EV, EV/risk, target/stop probabilities, maximum risk, liquidity, fill risk, and
authority/calibration state.
Unavailable families retain a labeled row instead of disappearing. `UNCALIBRATED` is displayed
with scenario authority. Clicking a row preserves the stable `strategyKey` across
ScenarioSet refreshes and selects the matching chart pair when one exists. It does not create,
stage, arm, or submit an order.

When forecast-compatibility evidence is present, the ribbon displays its shadow population count
and each matching row's `HIGH`, `MEDIUM`, `LOW`, or `INDETERMINATE` fit. The decision inspector shows
the same fit and economic-breakeven touch evidence for the selected row. Every label says `SHADOW`;
these values do not filter, reorder, authorize, or manufacture a strategy in the browser.

For a selected expression, the decision inspector also exposes net Delta/Gamma, Theta per day,
forecast-direction Greek P&L, cost-stressed EV, and the individual setup/economics/Greek/cost/
freshness/compatibility checks. This separates “the forecast points up/down” from “this structure
can respond economically to that path.”

The TastyCast overview retains its compact horizon cards and adds an operator-controlled model
detail disclosure containing each published member's identity, status, weight, P(up), expected
return, and sigma. The browser displays the supplied ensemble composition; it does not recalculate
weights or promote challenger models.

### Predictive chart semantics

[`PredictiveChart.tsx`](ui/src/components/PredictiveChart.tsx) uses:

- white: actual underlying history;
- neutral P10–P90 and P25–P75 cone: one underlying forecast;
- green: selected call P&L distribution, not a second stock forecast;
- purple: selected put P&L distribution, not a second stock forecast;
- left axis: underlying price;
- right axis: option P&L percentage when modeled fans exist;
- strike/breakeven lines: explicitly captured or modeled authority.

When an open position is selected, that position owns the chart rather than being mixed with an
unrelated auto-scanned call/put pair. Orange shows its actual after-cost return-on-defined-risk
history; BUY/SELL leg strikes, entry/current markers, and exact target/stop levels are overlaid.
The maturity strip shows open P&L, return on risk, elapsed/time-stop progress, manager action, entry
target-before-stop, stop-before-target, directional edge, and a causal event
sparkline only when those fields are authoritatively published. Missing position-level scenario
evidence renders as `Awaiting position ScenarioSet updates`; the browser never estimates trade economics from
price movement. Selecting a row in the position monitor changes the charted trade. Risk-required
and management-blocked positions receive selection priority by default.

Modeled comparisons are accepted only when the call and put are both `SCENARIO_EVALUATED`, both
publish non-empty P10/P25/P50/P75/P90 return paths, and both name the same immutable
`scenarioSetId`. The default is a locked same-strike pair nearest current spot. Display selection is
keyed by stable contract identity rather than the forecast-vintage comparison ID, so a new
ScenarioSet updates the selected contracts' evidence without looking like a strike carousel. The
header strike selector locks any user-selected pair. AUTO is explicit opt-in and advances the
complete pair every 3.2 seconds; hover pauses it. It never alternates call and put as independent
slides. Projection changes morph the actual path, underlying bands, and both option fans over
roughly 180–300 ms through `requestAnimationFrame`; the component mutates SVG presentation
geometry directly and does not schedule React state updates per animation frame. Reduced-motion
clients receive the authoritative target geometry immediately. Animation is cosmetic and never
feeds model or trading logic.

The price chart stores at most the latest ten minutes of published actual history and defaults to a
two-minute visible past window. Independent operator controls select one, two, five, or ten minutes
of history and `TIGHT`, `NEAR`, `FIT`, or `WIDE` price domains while preserving the underlying
forecast evidence. `NEAR` is the default. `TIGHT` and `NEAR` are absolute locked viewports centered
on spot when entered; incoming projection updates move within that viewport but cannot recenter or
rescale it. The operator can drag the SVG vertically to pan the locked price domain. Changing the
symbol, selected pair, or selected position establishes a fresh viewport. Deliberate tighter zoom
may clip outer forecast/strike geometry instead of changing it. Clicking the price-scale label
resets to `FIT` and resumes automatic tracking. The left axis automatically uses cents when tick
spacing is below one dollar. During startup or immediately after a
session-engine restart, its left boundary contracts to the real history that exists (with a
30-second minimum context) instead of reserving an empty plot. It does not synthesize backfill, and
it deliberately avoids a full-session axis because that would compress the 1–15 minute forecast and
option fans into an unreadable region.

When only captured chain references exist, [`optionReferencePairs`](ui/src/domain/contractPairs.ts)
builds bounded outward call/put display pairs by expiration around current spot. The chart shows one
green call strike and one violet put strike together, with AUTO/LOCKED pair controls, while an
explicit `OPTION P&L FANS UNAVAILABLE` notice states that fresh ScenarioSet evaluation is missing.
Reference-only pairs contain no premium, breakeven, EV, or P&L geometry, and the browser does
not derive any. The Pair Intelligence table keeps every reference labeled `CHAIN ONLY`. When no
complete pair or no chain was captured, the UI states that condition instead of inventing strikes.

### Operating context

The header can request Normal/Extended, SIM/LIVE, and PROD/CERT and display connection state plus broker round-trip latency. The request is pending until the backend echoes it. Fetch time, quote age, animation delay, and replay speed are not broker latency. Selecting LIVE neither arms nor enables submission.

### Positions

[`PositionMonitor.tsx`](ui/src/components/PositionMonitor.tsx) separates SIM and LIVE, shows manager action/trigger/policy/freshness, excludes closed rows from the active table, bounds initial display to 100 rows, and makes each authoritative row keyboard/click selectable for the chart. It never infers management authority for an external broker position. [`PositionMaturity.tsx`](ui/src/components/PositionMaturity.tsx) renders only published policy, mark, and scenario evidence.

---

## 18. Concurrency, backpressure, and performance

[`platform/src/lanes.rs`](platform/src/lanes.rs) defines independent bounded lanes for market ingestion, journal persistence, position management, live risk/gate, snapshot generation, prediction, option scenarios, research projection, and UI.

Critical market/journal/position/risk/snapshot lanes never discard committed state; full capacity returns `BACKPRESSURE_REQUIRED`. Only prediction, option-scenario, research-projection, and UI lanes may replace obsolete work for the same key, with separate accepted/replaced/dropped/backpressure counters.

Conceptual priority is position safety → ingestion/journal → live risk → snapshots → simulation management → prediction → scenarios → research → UI.

### 18.1 Bounded measurement

[`platform/src/performance.rs`](platform/src/performance.rs) implements fixed-size microsecond
histograms. Each named stage retains only 22 counters plus count, total, and maximum, then publishes
count/mean/p50/p90/p95/p99/max. It cannot grow with event count. The same report includes bounded
counters and last-value gauges plus `/proc/self/status` RSS, peak RSS, and thread count.

The continuous engine atomically writes
`<state-dir>/performance-session-report.json`. Instrumented boundaries currently include:

```text
journal read/tail catch-up
  → event application
  → option-surface and simulation-market update
  → fast hot-trigger / fire decision before slower derived work
  → snapshot
  → mover update
  → baseline prediction
  → ScenarioSet
  → contract projection
  → vertical generation and batch evaluation
  → fast magazine build and freshness distribution
  → candidate selection / durable simulation evidence
  → projection serialization and publication
```

The report also exposes journal records consumed, processing-slice budget exhaustion, projection
snapshots submitted/delivered/replaced, focused symbols, open positions, blocked-position
count/duration/reasons, checkpoint size/count, and source age. It explicitly says allocation
counting is not enabled; P1 did not put a global allocator hook on the market hot path. Synchronous
stages have no separate queue-wait measurement. Those limitations are part of the data product,
not hidden assumptions.

[`tasty6-projection-server`](apps/tasty6-ops/src/bin/tasty6-projection-server.rs) separately exposes
read-only bounded transport telemetry at `/projection-api/performance`. It measures snapshot
validation, cache replacement, REST delivery, and changed SSE preparation, and counts reconnects
and coalesced generations. UI transport timing never becomes market or model authority.

### 18.2 Warm recovery

The continuous engine writes `runtime-checkpoint.bin` and a human-readable
`runtime-checkpoint-status.json` every configured interval (180 seconds by default) and once on clean
shutdown. The CBOR payload contains only bounded continuation state: snapshot builder/current
snapshot, mover/tracker state, rolling forecast/UI state, latest option surfaces, SIM exchange and
position state, focus sets, counters, recovery buckets, and the exact source journal offset. It does
not contain the full historical market stream.

The envelope binds:

```text
checkpoint schema
code-version digest
runtime-configuration digest
canonical source path
source device + inode
exact frame-boundary byte offset
primary symbol
payload length + SHA-256
```

The checkpoint is capped at 256 MiB, written through `.partial` plus atomic rename, and refused
while simulation/position evidence is still waiting for durable commit. Checksum/schema corruption
fails closed. Code, configuration, source identity, or primary-symbol mismatch makes the checkpoint
incompatible and triggers cold reconstruction rather than partial trust. A restored reader seeks to
the validated frame boundary and consumes only the tail. Each process still creates a new derived
run directory, so restart never appends new evidence into a prior run.

A retained-journal proof consumed 32,939 records during the cold pass, wrote an approximately
2.1 MiB checkpoint at source offset 56,009,101, and restored that exact offset in the next process.
The warm pass consumed zero historical records. Both isolated processes completed in approximately
1.1 seconds, with roughly 21.8 MiB cold and 27.6 MiB warm RSS in the final reports. This qualifies
the mechanism for that bounded workload; it does not yet qualify the `<5 s` recovery objective
against a live, growing, full-session journal.

### 18.3 Option and projection cost controls

[`options/src/evaluator.rs`](options/src/evaluator.rs) builds one contiguous row-major
`ContractScenarioMatrix` for all eligible legs in one immutable ScenarioSet. Each contract is
decoded and valued once across the shared scenario grid; every vertical is then composed from two
cached rows. Batch and one-at-a-time evaluation have an explicit equivalence test. This removes
repeated leg repricing without changing probability, cost, lineage, or ranking semantics.

The session engine replaces pending generations in a capacity-one Tokio watch channel and a
background sender publishes one length-prefixed, size-bounded `ProjectionSnapshot` over a
mode-0600 Unix socket. `tasty6-live-state` validates and stores current symbol/global state in one
SQLite `:memory:` database, then fans atomic snapshots to subscribers. The projection server swaps
one `Arc<ProjectionSnapshot>` into its cache; REST and SSE read that cache. Normal live operation
sets `--persist-projection-files=false`, so projection churn creates no SSD writes. Explicit replay
and compatibility workflows may still request atomic files. The engine never waits for the browser
or projection server, and malformed, oversized, older, or missing generations cannot outrank the
authoritative source/checkpoint.
The publisher establishes the Unix connection before serializing the latest snapshot, so an absent
consumer cannot cause repeated encoding of undeliverable generations. Metrics separately expose
submitted count, last delivered generation identity, delivery count, successful connections,
reconnections, obsolete replacements, and transport errors.

Position marking, once-per-second policy decisions, five-second durable maturity samples, and
ScenarioSet probability refresh remain distinct cadences. Performance output separates blocked
management by reason. Fresh quotes can therefore support mark authority independently of stale
forecast/Greek authority where the position policy allows it; the system never manufactures a
probability to clear a management block.

### 18.4 Modes, budgets, and evidence still required

`NORMAL`, `DEGRADED`, and `OVERLOAD` are derived from recovery, source age, and critical
backpressure. P1 only reports these modes. It does not yet dynamically reduce scenario paths or
forecast frequency, and no mode may weaken ingestion, journal durability, position marks/exits, or
risk. The retained old-journal smoke correctly reports `OVERLOAD` because source age is stale.

Engineering objectives remain:

```text
event → snapshot                 p95 < 10 ms; p99 < 25 ms
snapshot → baseline prediction  p95 < 250 ms
current TastyCast tick          p95 < 100 ms
ScenarioSet + 12 contracts      p95 < 50 ms
vertical generation/ranking     p95 < 100 ms
position policy evaluation      p95 < 20 ms
projection generation           p95 < 50 ms
authoritative SSE update age    p95 < 500 ms
source → UI                     p95 < 1 second
warm restart                    < 5 seconds
500 positions                   bounded RSS
full session                    no positive post-warm-up RSS slope
```

These remain engineering targets, not accepted end-to-end SLOs. The read-only server performs 4 Hz
change detection while browser animation is independent of authority. The 500-position controlled
soak and retained cold/warm checkpoint smoke cover narrower scopes. Still required are a complete
regular session, a 6–8 hour synthetic maximum-load run, RSS/storage slope analysis, allocation
profiling, journal `sync_data` measurement before durability-policy changes, and causal latency
correlation across process boundaries. Detailed implementation/qualification boundaries are in
[`docs/performance-p1.md`](docs/performance-p1.md).

---

## 19. Data products and authority hierarchy

```text
provider raw record
  > verified canonical event
  > reconstructed point-in-time snapshot
  > lineage-complete mover/TastyCast/Wave/option/simulation event
  > reproducible research report
  > immutable validated setup
  > current gate + risk + health decision
  > broker acknowledgement/fill/reconciliation
```

A browser projection never outranks the journal or broker.

Normal-session persistent artifacts are intentionally small:

```text
data/learning/calibration/                    changed bounded checkpoints
data/learning/online-mirror-policy.json       bounded aggregate; no raw outcomes
data/operations/<session>/                    compact status/performance summary
data/safety-ledger/<session>/                 nonempty SIM/position/operator/control journals
```

Explicit capture/replay campaigns may additionally create:

```text
data/recordings/<session>/ raw.t6j, normalized.t6j, reports/manifests
data/replay/<session>/ canonical.t6j, snapshots.t6j, reports/manifests
data/movers/<session>/ movers.t6j, tracking.t6j, tracking-roster.json
data/live-read-only/<session>/wave/ frames, actions, evaluations, latest state
data/pipeline/<session>/ predictions, labels, options, simulation,
                         position-management, research, ui, engine report
```

Those campaign artifacts are not produced by the normal RAM-first session. Outputs refuse
overwrite or publish through `.partial` plus atomic rename. A qualification marker—not the
existence of a directory—is the acceptance gate.

---

## 20. Qualification evidence and scope

Recorded atomic markers show:

- complete-session recorder: PASS;
- raw replay repeatability: PASS;
- normalized replay equivalence/repeatability: PASS;
- raw/normalized mover ranking equivalence: PASS.

The historical local `full-stream-checkpoint-20260916/engine-report.json` reports
`BUILD_9_FULL_SIMULATION_EVIDENCE_COMPLETE`, 2,805 expected/actual observations, zero missing,
reconstructable P&L, and a frozen evidence-bundle digest. The same checkpoint's option authority is
blocked and research is negative. The retention-managed report is not a tracked repository file.
Therefore:

```text
validated setups: 0
live promotions: 0
published broker-write capability: NONE
```

A replay hash proves determinism for that code/config/input, not profitability. A soak proves behavior for that workload, not fill realism. A live safety test proves controls execute, not authorization to risk capital.

The current repository verification baseline passes the full Rust workspace all-targets test suite,
workspace formatting, strict Clippy, UI typecheck/lint, the production UI build, and all 122 Vitest
tests. These tests cover
contracts, rendering, authority validation, and safety failure modes; they do not replace a
chronological market-session or M18 Wave qualification.

TastyCast V2.0 has separate documented smoke evidence: twelve forecasts, eight matured one-minute
outcomes, `WARMING 8/30`, a bounded conformal checkpoint, and broker-write `NONE`. V4 and Wave code
verification adds implementation evidence only; neither has a representative promotion campaign.

---

## 21. Failure behavior

| Failure | Required response |
|---|---|
| Journal/frame/hash mismatch | Stop; do not continue with partial trust. |
| Unknown schema | Reject loudly. |
| Raw/normalized divergence | Fail qualification. |
| Missing prediction frame | Fail completeness. |
| Stale underlying sample | Abstain or mark ineligible. |
| Missing/stale option quote or Greeks | Research-only/unavailable; no promotion. |
| Missing, future-dated, stale, mismatched, or excess-authority Wave evidence | Reject the attachment; keep TastyCast control unchanged. |
| Accelerator output mismatch or missing CPU fallback | Disable the accelerator; CPU remains authority. |
| Malformed OpenAI output or an unlisted tool request | Reject the assessment/experiment; no operating state changes. |
| Missing spread leg | No atomic candidate/fill. |
| Critical lane full | Backpressure or fail closed; do not discard committed work. |
| Obsolete research work | Coalesce only same-key obsolete generations and count it. |
| Unhealthy position mark | `MANAGEMENT_BLOCKED`. |
| Unknown broker state/reconciliation mismatch | Block gateway. |
| Gate not promoted | Revoke ARM and reject. |
| ARM mismatch/expiry/reuse | Reject; never reuse lease. |
| Uncertain broker submission | Do not retry; reconcile by external ID. |
| External position without policy | Display as unmanaged and management-blocked. |
| Missing UI data | Show explicit availability; never fake it. |

---

## 22. Remaining integration plan

In dependency order:

1. Qualify the integrated dynamic mover/subscription controller over a complete regular session,
   including admissions, releases, 15-minute refreshes, capacity swaps, reconnect recovery, and
   journal replay.
2. Qualify `run-read-only-market-session.sh`, TastyCast, trade qualification, and the session engine
   together for a complete regular session. Retain prediction completeness, matured outcomes,
   option freshness, atomic projections, restart separation, staleness degradation, and SSE age.
3. Qualify the integrated ScenarioSet, contract/spread, bounded selector, simulated exchange,
   position manager, pins, probability refresh, and research ledger. Account for every rejection,
   expiry, fill, close, and lineage edge without using browser-derived economics.
4. Accumulate enough causal sessions to evaluate TastyCast conformal coverage, direction
   calibration, barrier/competing-risk skill, regime stability, and
   after-cost expectancy. V4 A0–A5 controls remain frozen and separately scored; no challenger may
   silently replace an incumbent.
5. Run the Wave M18 identical-opportunity campaign over representative chronological sessions.
   Compare TastyCast and Wave on the exact same opportunities using all required economic, timing,
   safety, calibration, and tail metrics. A passing point estimate is insufficient; the governed
   activation remains unavailable until the complete report is eligible.
6. Qualify Wave selection and Wave position management as separate components. Activation of one
   must not imply activation of the other, and every Wave exit remains subordinate to risk exits and
   the 600-second ceiling.
7. Evaluate OpenAI tactical assessments and post-session research proposals only as shadow evidence.
   Measure schema/tool failures and replay-experiment usefulness without allowing an assessment to
   change policy, ranking, management, promotion, or execution.
8. Complete the forecast-compatibility campaign: observe at least five qualified SHADOW days before
   SOFT, then at least twenty qualified SOFT days before HARD. Review false-prune,
   missed-positive-EV, Brier-skill, and scenario-CPU evidence; never bypass the artifact path.
9. Run Performance P1 qualification: a 6–8 hour synthetic maximum-load workload (100 discovery
   underlyings, 20 focused roots, 240 contracts, 500 positions, maximum mover churn, 4 Hz UI), then
   a complete regular session. Retain latency tails, queue/backpressure counters, RSS/file-growth
   slopes, checkpoint size/restore time, projection dedupe, and source-to-SSE age. Profile
   allocations and benchmark journal flush/`sync_data` before changing durability classes.
10. Make rolling features incremental and measure tiered model cadences. Introduce
   explicit cancellation tokens only when forecast/scenario work moves to asynchronous workers;
   the current synchronous engine does not accumulate a stale scenario-job queue.
11. Project reconciled LIVE positions only after the authoritative mode controller and broker
   reconciliation source are attached; SIM and LIVE populations must remain physically distinct.
12. Implement the authoritative mode controller and measured broker round-trip source behind the
    existing context request contract; the server must continue to reject unactivated contexts.
13. If a setup passes, publish it immutably and run a shadow-gate campaign across full, eligible,
    would-be-live, and rejected populations.
14. Only then rehearse human-confirmed minimum-size operation through reconciliation, ARM, ticket,
    atomic complex-order dry-run, risk, kill switch, audit, and twin paths.
15. Add full OI/GEX/IV-surface analytics only as point-in-time, versioned, replayable evidence. Wave
    OI terrain is structural context and must not be relabeled as an already-qualified Greek surface.

---

## 23. Definition of operational v1 completion

The repository contains implementations for Builds 0–16, but operational completion is not established by the existence of types and CLIs. An honest v1 requires:

```text
qualified real capture
→ equivalent raw/normalized replay
→ safe daily mover/subscription rotation
→ complete prediction dispositions and a lineage-complete TastyCast control
→ Wave evaluated on identical opportunities and either qualified or honestly left inactive
→ fresh option surfaces and contract projections
→ after-cost defined-risk evaluation
→ reconstructable simulated fills and positions
→ delayed outcomes and reproducible research
→ validation that either promotes a setup or honestly promotes none
→ shadow measurement without simulation contamination
→ one authoritative lineage visible end to end in the UI
```

Live trading is an additional privilege, not a research-completeness shortcut. Until an active setup and deliberately enabled isolated gateway exist, the correct state is `LIVE LOCKED` and broker-write capability `NONE`.

---

## 24. Governing rule

**Data before models. Replay before optimization. Prediction before trade construction. Control
before challenger. Fresh authority before option economics. Simulation before validation.
Validation before promotion. Shadow before capital. Human confirmation before automation. Preserve
the complete predictive stream throughout.**

That rule is embodied by immutable events, dual replay levels, explicit dispositions, bounded-memory
state, the unchanged TastyCast control, an isolated Wave challenger, conservative simulation,
versioned evidence, fail-closed gates, authority-free AI research, and the isolated ARM-protected
live gateway.
