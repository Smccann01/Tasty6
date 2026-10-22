# Build Status

Acceptance gates are recorded here. A later failure or contract change reopens affected gates.

## 2026-09-30 high-throughput motion-learning SIM

- Added a broker-disabled motion laboratory beside the selective portfolio simulator. Action Hunter
  `HOT`/`ATTACK` roots can open up to ten balanced one-lot experiments per warm frame across every
  generated bullish, bearish, credit, debit, and range family, with 128 experiments open or
  pending at once. Portfolio position, order, loss, and defined-risk budgets remain unchanged.
- Exploration intentionally admits negative-model-edge controls when quotes are executable. Closed
  outcomes immediately update compact symbol × regime × structure-profile statistics in RAM;
  UCB scoring favors untested profiles and then adapts to realized after-cost return. Raw motion
  trades are discarded and never appended to the counterfactual journal.
- Confirmed attack roots may preempt an ordinary young option root after two observations. Ordinary
  hot/watch roots still obey the five-minute residency rule, preserving the anti-churn network
  bound. Open-position pins retain first priority.
- The trading chain now defaults to four OTM strikes per side, bounded at eight contracts per root
  and three roots (24 contracts total), so low-delta shorts retain farther protective wings.
- Credit construction evaluates complete DTE-applicable playbook alternatives. The zero-DTE row can
  therefore admit its 5–15 delta structure without borrowing the incompatible 33%-of-width rule
  from another template.
- Source freshness is monotonic across out-of-order provider quote, Greek, and summary timestamps,
  preventing an older event from falsely regressing the live-tail clock.
- Archived and discarded positions are now removed from the internal position manager as well as
  the outer runtime maps, closing the duplicate-retention leak that would otherwise grow with a
  high experiment count.
- Workspace all-target compilation, options tests, recorder tests, focused session-engine tests,
  and strict workspace Clippy pass. A regular-session volume and outcome canary is still required
  before claiming a measured daily experiment count.

## 2026-09-30 RAM-first live SIM operation

- Normal live capture no longer persists raw provider payloads. Frames are normalized in memory
  and discarded; the transitional normalized bus and every research journal live in tmpfs.
- The live runner is restricted to SPY for the next canary, disables dynamic mover-option rotation,
  and caps each complete transient session at 1 GiB. The volatility shadow no longer duplicates the
  43-underlying mover universe.
- TastyCast forecast, model-forecast, and outcome journals are disabled in live operation. Matured
  horizons immediately update conformal, direction, model-skill, and residual state in RAM; only a
  changed compact learner checkpoint is persisted.
- Durable evidence is limited to nonempty SIM execution, position, operator, and fly-by-wire
  journals plus compact status/performance summaries. Broker-write capability remains `NONE`.
- Both session services enable network and I/O accounting, disable swap, and enforce hard memory
  ceilings. Morning readiness verifies tmpfs capacity, the learn-then-discard flags, compressed
  fast-magazine release support, and installed accounting policy.
- Recorder integrity summaries count accepted provider frames and application payload bytes before
  parsing, including in discard mode. This provides a bounded-stream volume measurement on hosts
  where user-systemd cannot expose kernel IP byte counters.
- A 60-second source-attributed canary accepted 8,439,789 application bytes: 7,721,285 from the
  one-time SPY option-chain snapshot, 702,888 from one-time optionability validation, and only
  12,426 from the continuous bounded DXLink stream. Background metrics and daily-bar polling are
  now restricted to the configured SPY scope; VIX remains the explicit risk context.
- A 90-second live read-only canary processed 132 normalized events and five forecasts, matured one
  online outcome, generated no raw or forecast evidence journals, peaked at 2,965,504 transient
  bytes, removed the entire tmpfs session at shutdown, and retained a 14,433-byte fly-by-wire
  ledger. The canary remained SIM-only with broker-write capability `NONE`.
- The post-learning purge removed legacy raw recordings, replay copies, smoke-session evidence,
  UI history, and the 1.98 GB example database. Persistent `data/` fell from about 11 GB to 9.6 MB;
  compact calibration, policy/skill artifacts, qualification metadata, and the safety ledger were
  retained. The root filesystem now has about 93 GB free.

## 2026-09-26 One-shot loss protection V5

- Every automatic hot-path root entry now requires a fresh opposite-side protection ticket at no
  more than the root's defined risk. The daily-order check reserves capacity for that ticket while
  the root is open.
- Protection is based on post-fill adverse excursion, not opening spread friction: watch begins at
  −6%, and two healthy one-second marks at or below −10% make the root eligible. A 500 ms opposite
  breakout closes the root first and only then performs the final gate and SIM submission.
- A persisted chain permits exactly one reversal. Generation one cannot reverse, cannot increase
  root risk, and closes when combined after-cost chain P&L reaches +2% of root risk or an ordinary
  risk exit fires. A stale, missing, oversized, or rejected reversal leaves the account flat.
- Reversal submission is not treated as a fill. The closed root remains `REVERSAL_REQUESTED` until
  execution evidence confirms the complete replacement spread; only then does the chain become
  `REVERSED`. Rejection, cancellation, or expiry settles it as `FLATTENED`, with the sole attempt
  consumed and no retry. Closed roots awaiting settlement are retained so this transition cannot
  be lost during projection compaction.
- TastyCast's old directional opinion may not veto protection after observed loss invalidates the
  premise, but data health, ticket/quote freshness, economics, `consider()`, order capacity, daily
  loss, overlap, and portfolio risk remain binding.
- The position projection and cockpit expose protection state, direction, trigger, generation, and
  reversal usage. Research attribution groups root and child by chain and reports reversed,
  recovered, and profitable chains using observed after-cost SIM P&L.
- Focused position-manager and end-to-end session-engine lifecycle tests cover close-before-reverse
  and the one-reversal ceiling. Broker-write capability remains `NONE`.

## 2026-09-26 Fast directional and reversal policy V4

- Fast shelves now use separate direction-conditioned ScenarioSets instead of valuing both sides
  through one unconditional forecast. The explicit SIM-learning prior is 65% continuation, 25%
  failed breakout at 65% magnitude, and 10% stall; TastyCast supplies magnitude and retains its
  cached hard veto.
- Ordinary breakouts still require 1,000 ms persistence. A breakout opposing an open Wave requires
  500 ms, exits first, and may bypass only the symbol cooldown for a same-tick replacement. All
  quote, economics, `consider()`, liquidity, capacity, loss, and portfolio gates remain binding.
- Fast positions now record an exact fixed-point conservative entry-liquidation baseline. The
  ordinary −20% stop measures excursion from that baseline with two-mark confirmation and no
  90-second delay; a separate −40% total after-cost circuit breaker remains absolute. Natural-side
  fills, slippage, fees, and reported P&L are unchanged.
- Entry eligibility is now an invariant: immediate-liquidation return must exceed the configured
  stop plus five return-on-risk points of headroom. With the compiled −20% stop, the effective
  floor is −15%; changing the stop automatically changes the floor, preventing the policies from
  drifting apart. The compiled daily order ceiling is restored from 48 to 12. The session launcher
  supplies the America/Chicago trading date, and a
  bounded atomic daily SIM state preserves selected/filled counts and realized losses across an
  intraday process restart instead of reconstructing the cap from closed trades alone.
- New trade-ledger rows separately retain entry fees, modeled entry slippage, initial round-trip
  spread cost, exit fees, closing spread cost, initial liquidation P&L/RoR, and the governing stop.
  Research output aggregates P&L by exit cause and by initial-friction band. Historical rows that
  predate these fields remain usable but report an explicit coverage gap rather than inferred data.
- Audit overflow and operator pause are independent. Successful durable queue drain automatically
  clears only audit backpressure; an operator pause still requires an audited resume command.
- End-of-day shutdown escalates SIGINT → SIGTERM → SIGKILL within bounded windows before journal
  verification, learning, and storage compaction. Checked-in user units load `TASTY6_HOME` from a
  generated private environment file; `install-user-services.sh` resolves the invoking checkout,
  so the units contain no username, Desktop, Downloads, or repository-location assumption.
- Focused position, Wave, and session-engine tests pass. Representative regular-session outcome
  validation remains pending; this release is still SIM-only with broker-write capability `NONE`.

## 2026-09-26 Directional-breakout SIM admission

- Replaced the fixed profitability-probability admission metric and ranking authority with causal range-breakout direction,
  aligned velocity, target-vs-stop directional edge, positive after-cost expectancy, and the
  existing portfolio-risk controls. That retired metric is no longer computed or recorded.
- Retired new admission-exploration samples. Completed historical samples remain
  readable, while real bounded SIM breakout trades now provide the primary learning population.
- A missing fast qualification no longer reduces the engine to a no-op shadow lane. It runs as
  `SIM_LEARNING_ACTIVE`; a matching qualification reports `QUALIFIED_SIM_ACTIVE`. Both have broker
  write capability `NONE`.
- Ordinary cached TastyCast abstention no longer blocks a ticket. Only strong cached directional
  opposition vetoes a breakout, and a missing forecast still fails closed.
- Acceleration without a causal range break cannot fire. The trigger requires one second of
  persistent breakout evidence, then final quote freshness, remaining excursion, after-cost
  economics, `consider()`, and risk gates still apply.

## 2026-09-24 Authoritative why-no-trade decision trace

- Added `FAST_WAVE_DECISION_TRACE_V1`, a no-authority read model correlating Action Hunter, the warm
  magazine, Wave/hot trigger, fire gate, SIM order, and position-manager lineage.
- The runtime now retains ordinary hot-trigger `HOLD` observations, including score and current vs
  required persistence, instead of recording only qualified fires or position exits.
- Every focused or magazine symbol publishes parallel lane states, exact blockers, retry condition,
  candidate quote/Greek/consider ages, policy versions, and bounded transition history.
- Specific candidate and final-consider reasons remain visible; a generic aggregate rejection never
  replaces them. Source/feed health is separate from strategy-policy rejection.
- Change-only `FAST_WAVE_DECISION_TRACE` evidence is drained to `fast-entry.t6j` on the warm clock.
  Trace audit overflow is visible and cannot delay a fire tick.
- The cockpit now has an operator-facing **Why no trade?** table and candidate-shelf drill-down.
  The browser strictly validates and renders the backend contract without computing decisions.
- Full Rust workspace/all-target tests, strict workspace Clippy, all 107 UI tests, and the production
  UI build pass.

## 2026-09-24 Calibration stability and pre-ignition structure repair

- Direction calibration is now compiled from raw probabilities with at most one observation per
  trading day × symbol × horizon × probability bin, fitted through weighted monotone PAVA, and
  frozen during the live session.
- A direction bin must independently meet the sample floor. Calibration that would reverse the raw
  side across 50% causes an explicit `DIRECTION_CALIBRATION_REVERSED_SIGNAL` abstention.
- The unqualified V1 factor-residual learner is now research-only: it may collect matured outcomes,
  but its correlated minute-level bins cannot rewrite served expected return or direction.
- `TASTYCAST_STRUCTURE_ADVICE_V3_MAGAZINE_STAGING` opens direction-aligned, credit-first family
  staging for an accepted forecast even when legacy Run momentum disagrees. Run remains evidence;
  it no longer owns construction timing.
- This historical release still used a retired profitability metric and shadow-only Fast Wave. The current
  `TASTY6_SIM_DIRECTIONAL_BREAKOUT_POLICY_V2` removes it from execution authority and enables the
  bounded SIM learning lane while retaining after-cost, freshness, risk, and final `consider()`
  gates.

## 2026-09-24 Admission reachability and operator truthfulness repair

- Candidate preflight now retains the concrete `consider()` rejection instead of overwriting it
  with the aggregate `NO_ELIGIBLE_CANDIDATE` marker. Every blocked magazine row exposes the gate
  that actually failed.
- Probability floors use a bounded numeric epsilon, so a binary representation such as
  `0.5499999999999999` satisfies the configured 55% boundary while non-finite values still fail
  closed.
- Shadow qualification and magazine arming now recognize DXLink's observed five-minute provider
  Greek cadence with a 330-second ceiling. Quote freshness remains independently strict at ten
  seconds for qualification, five seconds for warm magazine construction, and two seconds for the
  fire-tick last-look against each leg's freshest live quote.
- The decision rail calls non-executing evidence an `Analyzed expression`. When no structure family
  is authorized, its default analysis stays on the forecast-aligned side and ranks shadow-pass
  evidence ahead of rejected alternatives.
- Cockpit publishes the concrete Wave magazine block counts—such as expectancy, quote
  freshness, and cached-veto failures—next to armed/staged/blocked state.
- Fast Wave was shadow-only in this repair. The current directional-breakout release enables
  broker-disabled SIM learning without an activation; live broker capability is still absent.

## 2026-09-24 DXLink stale recovery and recorder isolation

- A regular-session incident left the recorder process and TCP connection alive after DXLink
  market frames stopped. The old watchdog journaled one `STALE` transition but never closed the
  socket, so the session could remain frozen indefinitely.
- The connection state machine now treats twenty seconds without `FEED_DATA` during the declared
  market activity window as a recoverable failure. It journals `STALE`/`DISCONNECTED`, reconnects
  with bounded exponential backoff, and declares `RECONNECTED` only after restoring the current
  subscription. A separate ten-second handshake deadline and five-second socket-write deadline
  close silent control-plane failures.
- Full subscription restoration is split into at most 200 event topics per frame. The first frame
  resets provider state and later frames extend it without reset; the qualified maximum roster is
  restored without one oversized message.
- Controlled qualification also reproduced DXLink's `ERROR` response on a half-open connection.
  Protocol errors now enter the same bounded reconnect path and replay the current authoritative
  subscription instead of terminating the recorder; repeated errors remain rate-limited by
  backoff.
- Dynamic mover control no longer receives events through a bounded channel awaited by the socket
  reader. It independently tails the already-durable normalized journal, so serial REST quote and
  chain hydration can delay roster preparation but cannot stop DXLink reads or keepalives.
- The full Rust workspace, strict all-feature Clippy, 99 UI tests, and production UI build pass.
  The exact release was pinned and deployed with broker-write capability `NONE`.
- Regular-session qualification first stayed healthy beyond the prior freeze age while the raw and
  canonical journals continued growing through full roster hydration. A controlled half-open test
  on the full 20-root magazine then recorded `STALE` at 18:12:12Z, `RECONNECTING` at 18:12:13Z,
  and `RECONNECTED` plus `SUBSCRIBED` at 18:12:18Z without replacing the recorder process.
  Thirty seconds after recovery, raw evidence had grown another 927,427 bytes, normalized evidence
  another 8,238,984 bytes, the engine was `LIVE_READ_ONLY_HEALTHY`, source lag was below one
  second, and SIM had resumed from its fail-closed stale state. The reconnect qualification gate is
  closed for this release; full-session endurance remains ordinary ongoing operational evidence.

## 2026-09-24 Admission exploration and after-cost edge calibration

- Operating SIM remains fail-closed behind its directional path events and existing `consider()` chain.
  Candidates that pass the complete shadow economics/freshness qualification
  floor can enter a separately counted `ADMISSION_EXPLORATION` research exchange.
- Exploration is capped at one deterministic candidate per accepted forecast and four open/pending
  positions. It obeys teacher exclusions, positive modeled and stressed EV, direction, liquidity,
  fill-risk, quote, and Greek gates. It has no operating, Daily P&L, or broker authority.
- Learning schema 11 removes the retired entry metric and records modeled/stressed EV,
  return on risk, liquidity, fill uncertainty, horizon, and regime.
- The compiler publishes a shadow-only after-cost edge artifact at global, structure,
  structure+horizon, and structure+horizon+regime levels. Review requires 100 completed samples,
  five evidence days, and a positive conservative 95% lower bound; no self-promotion exists.
- Preflight accepts schemas 1–10, validates the artifact's research-only authority, and allows an
  older store to migrate atomically during end-of-session compilation.
- Verification: the full Rust workspace, strict Clippy, 99 UI tests, and the production UI build
  pass. Dedicated tests prove research-exchange isolation, stressed-edge rejection, schema import,
  and insufficient-evidence behavior.

## 2026-09-24 Wave Attack two-clock operating upgrade

- Moved live option surface preparation, ScenarioSet construction, four-family spread generation,
  evaluation, static `consider()` preclear, and magazine construction to a coalescing background
  worker. The market-event lane consumes only the latest immutable completed generation.
- Action Hunter now drives the live bounded 20-watch / 5-hot / 3-attack focus from causal 250 ms
  acceleration features. SPY, QQQ, and open-position symbols remain pinned. Daily movers remain a
  discovery fallback, not fast-entry authority.
- Live option `MARKET_SUMMARY.openInterest` and current Greeks now build bounded OI terrain on the
  warm worker. The terrain is attached to Action snapshots and exposed to operators; it remains
  structural context, never a directional fire-tick trigger.
- Live warm-up exposed and closed the upstream subscription half of that contract: both initial and
  dynamically rotated option symbols now request DXLink `Summary` alongside Quote and Greeks, so
  `openInterest` can actually reach the warm OI builder.
- The live status helper now prefers the runtime projection over the checked-in stale UI fixture,
  and V3.1 preflight serializes an empty failure set as `[]` rather than `[""]`.
- Both directional shelves are constructed under `ABSTAIN`; the cached TastyCast direction controls
  arming/firing. Tickets carry an age-indexed remaining-excursion curve sourced from WaveForecast
  when available and a conservative deterministic fallback otherwise.
- Removed cloned-runtime preflight and durable journal writes from the hot lane. It now performs a
  bounded dynamic risk last-look, then binds the exact candidate through authoritative unchanged
  `consider()` only for a qualified SIM submission. Audit writes drain on the warm publication path.
- Fast positions prefer a direction-matched canonical sidecar `WaveId` and `wave_started_at`, so a
  locally fresh trigger cannot reset an already-old wave's late-entry clock. The existing risk
  manager remains dominant; cached Wave health now adds continuation, remaining-reward, exhaustion,
  and reversal exits before the 600-second ceiling.
- Added `FastEntryQualificationReport`, `FastWaveActivation`, and `tasty6-fast-qualify`. Generic
  Wave activation no longer authorizes changed entry timing. The historical V2 contract required
  `FAST_WAVE_HOT_TRIGGER_V1`, `FAST_WAVE_MAGAZINE_V2`, and `FAST_WAVE_FIRE_V2` and remains SIM-only.
- Separated deliberate confirmation from p95 ingest-to-decision, p99 hot-evaluation, and p95
  decision-to-submit metrics. Magazine health, Action focus, worker health, and latency are visible
  in `fast-entry.json`, engine status, and the browser cockpit.
- The deferred decision-audit queue is bounded at 4,096 records. Overflow pauses new entries and
  records the dropped-evidence condition in operator state instead of allowing unbounded memory
  growth or silent loss while the warm writer is unavailable.
- Gate status: **IMPLEMENTED / SHADOW BY DEFAULT / EMPIRICALLY UNQUALIFIED**. Software completion
  does not claim trading edge; representative identical-tape outcomes must pass the dedicated fast
  qualification policy before an activation can be issued.
- Verification: all 40 Wave tests and all 45 session-engine tests pass; full-workspace strict
  Clippy, the optimized Rust workspace build, UI typecheck/test/lint/production build, shell syntax,
  formatting, and diff whitespace checks pass. UI lint retains only its two pre-existing Fast
  Refresh warnings.

## 2026-09-23 Wave Trader deterministic operating slice

- Added an isolated `tasty6-wave` domain crate and JSONL replay executable implementing the
  SCAN → DETECT → FOCUS → ATTACK → MANAGE → LEARN challenger path. Its published authority is
  always `SIM_RESEARCH_ONLY_NO_BROKER_WRITE_AUTHORITY`; TastyCast remains the operating control.
- Froze serializable action, wave identity/state/forecast, remaining-value, playbook, attack,
  health, outcome, failure-attribution, tactical-shadow, and inference-backend contracts. Added
  stable namespaced IDs for their lineage.
- Added causal 5/15/30/60-second flow windows, OI terrain, abnormal-change ActionScore, bounded
  20/5/3 focus allocation, hysteretic wave-state transitions, separate deterministic specialist
  controls, and 30/60/120/180/300/600-second barrier races.
- Added after-cost real-contract selection with neutral single-leg/vertical competition and an
  ordered attack gate that cannot bypass the existing `consider()` result. Added risk-first wave
  management with the hard 600-second ceiling.
- Added post-hoc MFE/MAE, peak-time, barrier-first, false-ignition, and option-capture labels,
  separate trade-wave outcomes, and diagnostic failure attribution. Future observations enter only
  this label path.
- Added accelerator selection that requires warmed output equivalence and a valid CPU fallback.
  The tactical-assessment contract remains `SHADOW_ONLY_NO_EXECUTION_AUTHORITY`.
- Added the repaired horizon/factor residual learner, chronological logistic controls, deterministic
  GBDT challengers, strict holdout evaluation, identical-opportunity campaign qualification, all
  required economic/timing/safety metrics, and a no-bypass content-bound SIM activation artifact.
- Added the OpenAI tactical Responses tool loop with an exact read-only allowlist and strict output,
  plus bounded ignition/contract/exit analysts and a supervisor that can only propose replay
  experiments. Both paths use `store: false`; neither has policy, promotion, risk, or execution tools.
- Added Wave sidecar state publication, session-engine causal/authority validation, storage retention,
  runtime UI contract validation, and a dedicated operator Wave view. TastyCast remains untouched as
  the control.
- Verification: all 29 Wave domain tests, three OpenAI-host tests, and all 67 UI tests pass; focused
  and full-workspace strict Clippy pass; the complete Rust workspace test suite, UI typecheck/lint,
  optimized UI build, and optimized Rust workspace build pass. No empirical M18 qualification
  result, position-manager activation, or broker authority is claimed.

## 2026-09-20 TastyCast V4 Research Forecast Center

- The session engine can attach a research-only `v4ForecastCenter` projection from the current
  TastyCast forecast plus optional `skill-matrix-v4.json` and `campaign-state-v4.json`.
- The Research tab renders frozen controls A0–A5, competing-risk partition, IV change, skill-cell
  status, and campaign e-value. Authority is `RESEARCH_ONLY_NO_PROMOTION_AUTHORITY`.
  `pruningAuthorized` is false and live trading is `NONE`. The operator TastyCast panel is unchanged.
- The authoritative adapter rejects a Forecast Center that claims pruning or live authority.

## 2026-09-20 TastyCast V4 model-forecast ingest and A4/A5 scoring

- Learning schema 9 stores `model_forecast_examples` from `tastycast/model-forecasts.t6j`.
  The journal is optional so sessions that predate V4.0 still compile.
- The V4 skill matrix now scores A4 `P(target first)` on paired 1.0σ barriers and A5 ATM-IV
  direction against matured IV outcomes. Extra AVAILABLE model families with a barrier surface
  join the same touch labels. A0–A3 remain sourced from `barrier_examples`.
- Preflight accepts schema 8 or 9.

## 2026-09-20 TastyCast V4.2 campaign and sequential promotion

- Added a V4 campaign-manifest contract. Live campaigns must include frozen controls A0–A5.
  Identity is the SHA-256 of canonical JSON. The example
  `config/campaign-manifest-v4.example.json` is `EXAMPLE_NOT_STARTED` and cannot start a campaign.
- Anytime-valid evaluation uses a betting e-process and stitched Hoeffding sequence on day-level
  Brier deltas versus the **best other incumbent**. Assigned compiler lifecycle is capped at
  `REVIEWABLE`. `SOFT_AUTHORITY` / `HARD_AUTHORITY` cannot be self-assigned. Live trading remains
  `NONE`.
- Optional `--v4-campaign-manifest` writes `campaign-state-v4.json` with
  `NO_PROMOTION_AUTHORITY`. The compiler will not write `forecast-compatibility-activation.json`
  and refuses to evaluate while that activation file exists.
- V3.1 `TASTYCAST_V3_1_CAMPAIGN_001` is unchanged.

## 2026-09-20 TastyCast V4.1 skill matrix

- Learning schema 8 adds `skill_matrix_v4` and `residual_correlation_v4`. Schema 1–7 databases
  migrate atomically. V3.1 `strike-model-evidence.json` and `barrier_skill` are unchanged.
- The compiler rebuilds a hierarchical skill matrix for A0–A3 first-passage probabilities and a
  pairwise residual-correlation matrix. Published artifacts are
  `skill-matrix-v4.json` and `residual-correlation-v4.json` with
  `RESEARCH_ONLY_NO_PROMOTION_AUTHORITY`.
- The sidecar may load a prior-day matrix into status only. It cannot route, prune, or change SIM.
- Preflight accepts schema 7 or 8 and refuses a skill matrix that is not research-only.

## 2026-09-20 TastyCast V4.0 contract freeze

- Adopted the frozen V4 Master Program and ADR-0017. TastyCast is a multi-model forecasting
  system; `HARD_AUTHORITY` is forecasting/pruning only and never live trading.
- Frozen V3 controls A0–A5 (`TASTYCAST_BARRIER_ANALYTICAL_V1` through
  `TASTYCAST_JOINT_PRICE_IV_STUMP_V1`) as named research identities. Silent replacement is
  forbidden. The V3.1 campaign remains identity-pinned.
- Added lineage-complete `ModelForecast` / `ServedForecast` contracts in `tastycast/src/v4.rs`.
  The sidecar dual-writes `tastycast/model-forecasts.t6j` beside unchanged `TASTYCAST_FORECAST`
  events. `latest/{SYMBOL}.json`, compatibility, SIM selection, and the operator TastyCast panel
  are unchanged.
- TypeScript research types live in `ui/src/domain/tastycastV4.ts` and are not required by the
  authoritative adapter.

## 2026-09-18 TastyCast V3.1.1 evidence hardening

- Compatibility-rejected spreads now enter an isolated, bounded counterfactual simulator. It uses
  the conservative SIM fill/cost model and fixed target/stop/time policy, but has its own exchange,
  manager, capacity, lineage, and journal. It cannot consume portfolio risk, daily order limits,
  actual SIM slots, operator controls, or broker authority.
- Learning schema V4 retains completed counterfactual outcomes in a 100,000-row bounded population.
  The Research view now separates `rejectedPositiveModeledEvRate` from the realized profitable
  counterfactual rate and P&L; modeled opportunity conflict is no longer labeled realized failure.
- Strike-model segmentation is market-session-relative and DST-aware (`OPEN_0_15` through
  `POWER_HOUR`) rather than a coarse six-hour UTC bucket. Every segment is labeled `INSUFFICIENT`,
  `WARMING`, or `REVIEWABLE` from its unique evidence-day count.
- The evidence report now publishes both grid-macro Brier and time-integrated Brier. Hierarchy-score
  outcomes explicitly state `CONDITIONAL_ON_SIM_SELECTION` so the UI does not imply an unbiased
  all-opportunity population.
- Strict workspace Clippy, the full Rust workspace test suite, all 65 UI tests, UI lint/production
  build, and the optimized release workspace build pass.

## 2026-09-18 TastyCast V3.1 evidence qualification dashboard

- Learning schema V3 retains the analytical and learned-hazard probability, median touch-time
  estimate, model version, and authority for every matured barrier. Compatibility evidence also
  retains the shadow hierarchy score and a counterfactual compute-saving estimate derived from the
  measured per-candidate spread-evaluation cost.
- The daily compiler publishes `strike-model-evidence.json`. It compares the analytical control and
  prior-day challenger overall and by barrier distance, horizon, side, regime, symbol, and UTC
  time-of-day bucket. Metrics include Brier score, Brier Skill Score, discrete integrated Brier,
  touch-time MAE, false touch/economic prune rates, estimated evaluations/CPU time saved, and
  hierarchy-score buckets versus realized trade expectancy.
- Brier-delta confidence intervals use a deterministic 2,000-replicate trading-day block bootstrap;
  correlated barrier rows from one session are never treated as independent observations. Review
  eligibility requires at least ten completed evidence days, at least 3% Brier skill, an upper 95%
  delta bound below zero, and challenger touch-time MAE no more than 5% worse than control.
- The compatibility qualifier was tightened independently: SOFT requires at least 3% calibrated
  Brier skill and HARD requires 5%, with a negative upper day-block confidence bound. A point
  estimate that merely equals the analytical control can no longer qualify.
- The session engine loads only a bounded report carrying `NO_PROMOTION_AUTHORITY`, publishes it
  inside the read-only research contract, and the Research workspace renders the head-to-head
  dashboard and hierarchy/outcome evidence. This report cannot create activation artifacts or
  alter candidate selection, position management, or broker authority.

## 2026-09-18 learned first-passage shadow release

- Expanded the analytical strike-crossing control from the four terminal forecast horizons to a
  dedicated 30-second through 30-minute barrier-time grid. The existing terminal forecast remains
  authoritative; the finer grid only improves path and conditional touch-time resolution.
- Upgraded the bounded learning database to schema V2. Barrier examples now preserve trading date,
  causal feature cutoff, censor time, event observation, first-touch time, and the analytical
  median-touch control. The compiler builds a bounded empirical discrete-hazard artifact from
  unique censored episodes rather than treating non-events as missing data.
- The scheduled forecast sidecar may load only a structurally valid, prior-day artifact. It attaches
  learned cumulative touch probabilities and touch-time quantiles as
  `SHADOW_ONLY_UNCALIBRATED`; the learned challenger cannot change the analytical forecast,
  candidate pruning, ranking, SIM selection, position management, or broker authority.
- Split forecast acceptance into explicit research, calibrated, and strike-gate authority. A
  research-accepted uncalibrated forecast remains useful for evidence collection, while hard strike
  gating requires a current qualified HARD activation and is visible as a separate authority.
- Replaced sequential calibration clipping with sample-weighted alternating PAVA projections over
  barrier distance and horizon. Qualification now uses a chronological day holdout and publishes
  analytical versus calibrated Brier score, integrated Brier score, and touch-time MAE. Promotion
  fails closed without holdout evidence or if calibration does not beat the analytical control.
- Added a decomposed shadow hierarchy score—forecast quality, barrier compatibility, structure
  economics, and execution quality—to strategy projections. It is presentation/research evidence
  only; the existing authoritative ranking and SIM policy are unchanged.
- Hardened the RAM-first projection publisher so it connects before serializing, and separated
  delivered generation identity from delivery count, obsolete-generation replacement, successful
  connections, reconnects, and transport errors.
- Rust formatting, strict workspace Clippy, the complete Rust workspace test suite, all UI tests,
  and the production UI build pass. Chronological market evidence still has to accumulate before
  the hazard challenger or compatibility policy can be promoted; no LIVE authority was added.

## 2026-09-18 consolidated control-plane and operator release

- Added one immutable `TASTY6_OPERATING_POLICY_BUNDLE_V1` to the continuous engine. Forecast
  acceptance, option authority, compatibility, research qualification, SIM execution, fill, and
  position-policy versions now travel together with a bundle hash. SIM entry thresholds are read
  from the execution policy rather than duplicated constants.
- Added an authoritative decision-funnel projection with forecast accept/reject counts, option
  evaluations, selection/fill/open/close counts, rejection reasons, and three current-evidence
  policy counterfactuals. Forecast-aware position invalidation is visible as SHADOW evidence only;
  the fixed management policy remains the control until chronological qualification exists.
- Added an Operations workspace. It shows engine/recovery/performance state, the complete active
  SIM risk policy, funnel, rejection reasons, counterfactuals, pending orders, and shadow position
  management. Analysis controls were relabeled as `View session`, `View book`, and `Evidence`, and
  chart inspection now has an independent 1m/5m/15m/30m analysis-horizon selector when those
  authoritative forecast horizons exist.
- Added an optional loopback-only audited SIM command boundary. A command is atomically queued,
  bound to the current engine run ID, freshness checked, reason required, consumed by the engine,
  and written to `operator-commands.t6j` plus a processed receipt. Supported commands pause/resume
  new entries, cancel a pending SIM order, and force-close an open SIM position using a fresh
  authoritative liquidation mark. Marking/exits continue while entries are paused. Broker-write
  capability remains `NONE`; process restart remains outside this endpoint and under the service
  supervisor.
- Removed a high-frequency copy-amplification path: projection builders release their shared
  `MarketSnapshot` read aliases before the next snapshot mutation and reattach authoritative state
  only for matching events/publication.
- Corrected retention ordering to use the immutable timestamp encoded in each session name rather
  than directory mtime (learning compilation legitimately changes mtime). The transient allowlist
  now includes the actual `tastycast/forecast-outcomes.t6j` name. Two interrupted 2026-09-18
  sessions were journal-verified, compiled into the bounded learning store, and compacted; the
  oldest verified shell was then removed under the two-session retention rule. The active session
  was not touched. `cargo clean --profile dev` removed 3.4 GiB of regenerated debug artifacts;
  the complete target tree remains under 0.8 GiB with the release binaries/tests retained.
- Focused Rust compile and tests, replay tests, UI typecheck/lint/component tests, and production UI
  build pass (5 projection-server, 19 session-engine, 20 replay, and 64 UI tests). The release
  projection server is installed and healthy; its stale-run POST smoke test correctly returned
  `409` without queuing a command. Full-session tuning/qualification is still required before any
  shadow policy can be promoted.

## 2026-09-18 tuning T0/T1/T2 safety and bounded-runtime release

- Corrected forecast authority: adaptive conformal evidence scores interval coverage only and can
  no longer produce `ACCEPTED_CALIBRATED` for direction. Accepted forecasts remain explicitly
  `ACCEPTED_UNCALIBRATED` and carry `INTERVAL_CALIBRATED_DIRECTION_UNCALIBRATED` when applicable.
- Added conservative pre-entry liquidation eligibility. The selector models an immediate exit at
  natural-side quotes after entry commissions and exit fees, and rejects candidates already at or
  within five return-on-risk points of the configured stop. Fill uncertainty is capped at 15% of
  defined risk. The runtime also enforces twelve selected orders and $500 maximum realized loss per
  session, in addition to existing symbol cooldown, overlap, open-position, and portfolio-risk
  limits. Rejection reasons are counted in engine status.
- Live projections now retain open positions only; closed trades remain in the durable research
  ledger and Daily P&L view. Open mark histories are bounded to 72 five-second buckets. Once a
  closed trade is durably archived, its large runtime history and reconstructed order evidence are
  pruned from checkpoint state.
- Projection JSON is compact. The complete base view holds shared movers, open portfolio, and
  research once; symbol files hold local state, and the read-only server merges the shared fields
  before runtime validation/delivery. On the retained live shape, a representative symbol file
  falls from approximately 1.0 MB pretty-printed / 657 KB compact to 38 KB local payload.
- DEGRADED and OVERLOAD now slow noncritical projection publication to 1.5 and 2.5 seconds while
  ingestion and position handling continue. Default checkpoint cadence is three minutes.
- The post-session storage controller now has an exact allowlisted compaction step. Only after a
  matching `LEARNING_BUNDLE_VERIFIED` marker exists, and never for a golden session, the daily
  runner removes transient raw/normalized journals, runtime run journals/checkpoint, forecast and
  outcome journals, latest sidecar cache, and copied per-symbol UI files. Reports, status,
  checksums, learning marker, logs, and compact learning remain.
- Focused Rust tests pass (11 TastyCast, 14 session-engine, 3 projection-server, and 3 storage
  controller tests). Strict Clippy with warnings denied and formatting pass. The running 2026-09-18
  session was deliberately not restarted; the release applies at the next controlled start.
- **Acceptance boundary:** mechanisms are implemented and unit-qualified. Full-session latency,
  storage, forecast-skill, and after-cost trading gates remain open. No LIVE authority
  was added.

## 2026-09-18 daily P&L trade ledger

- Added a compact Daily P&L launcher at the bottom of the decision rail. It shows the latest
  published date, net session P&L, and trade count without displacing the forecast or open-position
  inspector.
- The launcher opens a responsive, read-only trade-ledger dialog. Date selection is explicit;
  realized P&L, open mark-to-market, net session P&L, win rate, expectancy, drawdown, and fees remain
  separately labeled.
- Every published trade exposes its atomic legs, timestamps, status/result, entry and exit cash
  flows, maximum risk, return on risk, duration, exit trigger, fees,
  current mark/manager freshness when available, and complete trade/prediction/candidate/policy
  lineage. Missing values remain unavailable rather than being estimated.
- The dialog supports outside-click and Escape dismissal, restores trigger focus, locks background
  scrolling, and becomes a full-screen ledger on phones. Dark, Light, 1440×900 desktop, and
  412×915 mobile renders were inspected.
- TypeScript typecheck, ESLint, all 64 UI tests, and the production Vite build pass.

## 2026-09-18 forecast compatibility staged lifecycle

- Implemented the complete software path from SHADOW observation through bounded learning,
  empirical barrier calibration, qualification reports, signed-by-hash activation artifacts,
  SOFT SIM gating, and HARD pre-scenario spread pruning. The three policies are independently
  versioned; an operating process cannot turn a shadow policy into a gate by changing a flag.
- The session engine now writes a dedicated append-only `forecast-compatibility.t6j`. The bounded
  learning compiler imports it idempotently, joins each decision to matured first-passage outcomes,
  and maintains capped per-structure/objective evidence plus prune, remote-barrier, missed-positive-
  EV, and estimated-compute-savings statistics.
- Added `tasty6-compatibility-qualify`. SOFT requires at least five SHADOW days, 1,000 observations,
  100 matured rejects, 200 samples per qualified bin, both sides of the five-minute surface, a
  remote-barrier rate no greater than 2%, and a rejected-positive-modeled-EV rate no greater than
  2%. HARD requires at least twenty SOFT days, 5,000 observations, 500 matured rejects, 500 samples
  per bin, a prior passing SOFT report, and tighter 1% / 0.5% error ceilings.
- Calibration uses realized barrier outcomes with Wilson uncertainty intervals, enforces monotonic
  probability by strike distance and horizon, forbids extrapolation, and expires after fourteen
  days. Missing, expired, malformed, under-sampled, or out-of-surface evidence passes through to
  full evaluation; it never becomes an operational rejection.
- SOFT preserves every full evaluation as a control but removes qualified rejects from new SIM
  selection. HARD removes only qualified rejected spreads before expensive ScenarioSet evaluation.
  Position management and broker-write authority are unchanged; long-contract hard pruning is not
  claimed by this release.
- The daily runner compiles learning and qualifies the next activation after the session. It
  installs only a passing artifact atomically. The current operating truth remains SHADOW because
  the required chronological campaign has not happened yet; no evidence or validation result was
  fabricated to activate SOFT or HARD.
- Strict Rust Clippy, formatting, the complete Rust workspace suite, UI typecheck/lint, all 64 UI
  tests, and the production UI build pass. Release binaries for the session engine, learning
  compiler, and qualifier were built. The regenerated Rust development cache was removed (4.7 GiB
  reclaimed); `target` is approximately 1.6 GiB and contains the release artifacts used by the
  scheduled session.

## 2026-09-18 forecast compatibility shadow rollout

- Added `TASTYCAST_FORECAST_COMPATIBILITY_SHADOW_V1` between cheap candidate construction and full
  `ScenarioSet` evaluation. It evaluates each long contract and all four vertical families against
  the same immutable TastyCast forecast, snapshot, horizon, and real broker strikes.
- The evidence is strategy-aware: debit expressions ask whether their economic breakeven is
  reachable, while credit expressions ask whether their economic breakeven is likely to remain
  defended. Strike touch is retained as secondary underlying evidence.
- This release is deliberately observation-only. The analytical first-passage surface is
  uncalibrated, so every record has `gateEligible: false`; no candidate is pruned, no ranking score
  is changed, every candidate still receives full scenario evaluation, and SIM selection is
  unchanged. Missing or out-of-surface evidence becomes `INDETERMINATE` and also passes through.
- Every decision preserves forecast, snapshot, candidate, structure, model, and policy lineage plus
  explicit reason codes. The top-level projection publishes aggregate pass/remote/indeterminate
  counts, and matching strategy rows expose `HIGH`/`MEDIUM`/`LOW` forecast fit with a `SHADOW`
  label. The browser validates the lineage and counts but computes no reachability or authority.
- This entry records the initial observation-only slice. The later staged-lifecycle release above
  implements promotion machinery, but activation still requires its chronological evidence gates.
- Strict Rust Clippy, the 20-test options suite, the 12-test session-engine suite, UI typecheck and
  lint, and all 64 UI tests pass. Release/live projection qualification is recorded separately once
  the staged producer is restarted.

## 2026-09-18 TastyCast V3.0 strike-crossing baseline

- Added an immutable two-sided first-passage surface at 0.5σ through 3.0σ for every published
  1/5/15/30-minute forecast. Each barrier carries touch probability, terminal-cross probability,
  and conditional P25/P50/P75 touch time. Its digest is bound into the final forecast identity.
- Added hard monotonicity enforcement and tests: touch likelihood cannot decrease as time expands,
  cannot exceed a nearer same-side barrier, and cannot fall below terminal-cross likelihood.
- The session engine now interpolates only captured broker strikes inside the modeled surface and
  publishes one exact Strike Map. The chart annotates selected call/put strikes with touch
  probability, while the TastyCast panel compares the nearest upside/downside strikes across all
  available horizons. The UI explicitly labels underlying touch probability.
- Delayed outcomes now record touch/no-touch and first-touch seconds for every standardized barrier.
  The learning compiler stores a bounded normalized population (100,000 total; 2,000 per
  horizon/side/distance bucket) and rebuilds modeled-versus-realized touch rate and mean Brier maps.
- Authority remains `ANALYTICAL_BASELINE_UNCALIBRATED`. This release creates an honest baseline and
  training labels; it does not claim a calibrated survival model, tick-perfect intrasecond labels,
  or first-target-before-invalidation probabilities.
- TastyCast/sidecar unit suites, session-engine compile, UI typecheck, and all 61 component tests
  pass. Full regular-session evidence, barrier calibration, and a chronologically qualified boosted
  hazard challenger remain open.

## 2026-09-18 bounded learning and transient-session retention

- Added the P2 RAM-first projection transport: a capacity-one latest-state publisher sends
  versioned, size-bounded snapshots over a private Unix socket; the projection server holds one
  atomic in-memory snapshot and prefers it for REST/SSE while retaining compact runtime JSON as
  failover. Journals, position transitions, outcomes, and warm checkpoints remain durable.
- Moved live presentation JSON from `ui/public` to `/run/user/<uid>/tasty6/projections`; archived
  end-of-session diagnostic views are copied only after writers stop. The UI source tree is no
  longer the live state bus.
- Deployed release engine SHA `dc1a3bd94aae8b48cc1810d706b4a74e70ebfd0b1c2db49f95fd44575b5cd9d6`
  through a zero-open-position controlled restart. The live service reported
  `UNIX_SOCKET_MEMORY`, a mode-0600 socket, connected/normal SIM state, broker write `NONE`, one
  persistent socket connection, and zero transport errors. Initial after-hours observation was
  approximately 1.2% engine CPU / 11 MiB RSS versus the obsolete process's approximately 86% CPU /
  439 MiB RSS; this is encouraging deployment evidence, not a full-session performance claim.
- Fixed the post-restart research denominator contract: archived filled/completed trades and the
  report/metric observation count now come from the same durable merged trade ledger. A new-process
  `selected_orders = 0` can no longer invalidate a projection containing completed historical
  trades. Release engine SHA `45d58a582608f99f7bb85abc614759a0c53a2d81f62b802543787ea9e64474fa`
  was deployed at a zero-position boundary and passed a live headless-browser contract check.

- Added an atomic active-view manifest between the session engine, projection server, and trade
  qualification sidecar. Stale per-symbol files are now non-authoritative even when they remain on
  disk, and snapshot/timestamp identity mismatches fail closed.
- Per-symbol freshness is derived from that symbol's decision boundary instead of the global SPY
  tail. Stale symbols lose option/spread evidence and SIM-active presentation. TastyCast evidence
  ahead of the engine's consumed source tail is rejected rather than joined to an older snapshot.
- Reduced projection amplification by publishing only the focused/position roster and persisting
  symbol evidence with a stable generated timestamp; the server derives wall-clock freshness.
- Replaced five atomic option-scenario quantiles with twenty equal-probability stratified paths
  interpolated from the same immutable TastyCast distribution. This removes coarse path steps while
  retaining explicit `tastycast_stratified_quantile_paths_v2` lineage.
- Research headline results now use the same durable cross-session trade population shown by the
  dated ledger, eliminating post-restart count/P&L disagreement.

- Added `tasty6-learning-compiler`, which joins immutable TastyCast vintages to matured outcomes,
  imports completed SIM trades, compresses causal payloads into SQLite, and rebuilds horizon/regime
  forecast skill plus structure-level trade skill. It retains at most 250,000 forecasts, 5,000 per
  horizon/regime, and 100,000 trades; the database fails closed above 2 GiB.
- Added a separate newest-512-per-horizon calibration population and a compact calibrator restore
  API. The compiler now atomically reconstructs shared `TASTYCAST_ADAPTIVE_CONFORMAL_V2` state;
  the scheduled sidecar consumes it across sessions rather than restarting calibration each day.
- Added `tasty6-storage-controller`. Daily operation retains the current and previous sessions and
  deletes older ordinary sessions only after an exact-session `LEARNING_BUNDLE_VERIFIED` marker.
  It refuses symlinks/path escapes, protects goldens, and enforces a 4 GiB live-session root.
- The market runner now checks for 20 GiB free before capture, verifies journals, emits a storage
  report, compiles learning, and then applies retention. Baseline research decisions were reduced
  from five-second to thirty-second cadence; TastyCast remains at fifteen seconds.
- Added `scripts/promote-golden-session.sh` for explicit regression fixtures. It requires a verified
  learning bundle, archives raw and normalized journals with Zstandard, restores and verifies both,
  hashes the bundle, and enforces a five-golden limit. Replay remains engineering-only and does not
  feed the live forecaster.
- Backfilled eight retained forecast sessions into the bounded store: 74,552 examples and nineteen
  completed SIM trades remain, with four active 512-observation conformal buckets. Historical
  position journals provide an idempotent fallback when a session predates the shared trade ledger.
  The migration then
  removed 8,912,357,372 bytes from nineteen verified or no-forecast transient sessions and retained
  the two newest full sessions. The exact irreversible deletion list is recorded in
  `data/learning/migration-retention-report.json`.
- Unit tests for calibration, compiler bounds, and safe retention pass. Complete regular-session
  operation under this new lifecycle remains to be observed at the next scheduled run; no learning
  metric is promoted or claimed as validated edge.

## 2026-09-17 light-mode trading palette correction

- Rebased Light mode on the requested trading-terminal tokens: `#F4F5F7` application background,
  `#FFFFFF` cards, `#E2E8F0` borders/gridlines, `#0F172A` primary text, `#64748B` muted text,
  `#10B981` bullish/favorable state, `#EF4444` bearish/risk state, and `#3B82F6` neutral selection
  and execution focus. Dark-mode tokens are unchanged.
- Removed dark surface remnants from Light-mode mover buckets, tab strips, chart zoom controls,
  TastyCast horizons, strategy expressions, spread metrics, position maturity, tables, research
  badges, and unavailable-data overlays.
- Blue now consistently indicates operator selection/focus; green and red remain reserved for
  market semantics. Put evidence remains violet and authority/warning/open-position state remains
  amber, preventing semantic color collisions.
- Captured and visually inspected a live rendered 1840×900 Light-mode workstation view. UI
  typecheck, lint, production build, all 58 component tests, and all 24 desktop/tablet/mobile
  browser cases pass. This is presentation-only and does not change market, forecast, SIM, or
  broker-write authority.

## 2026-09-17 forecast-first acceptance and expression gating

- Added `TASTYCAST_FORECAST_ACCEPTANCE_V1` as a causal gate between the underlying forecast and
  option-expression generation. It scores direction edge, calibration state, model consensus,
  regime confidence, and source-data quality; publishes the exact component values and reason
  codes; and classifies the forecast as strong/moderate bullish, neutral, strong/moderate bearish,
  or uncertain.
- The gate has three explicit dispositions: `ACCEPTED_CALIBRATED`,
  `ACCEPTED_UNCALIBRATED`, and `ABSTAIN`. Uncalibrated acceptance permits bounded SIM research only
  and does not claim predictive edge or live eligibility.
- The continuous option bridge can retain contract/scenario evaluations as counterfactual research
  evidence, but publishes no new expression/spread and the SIM selector opens no new position when
  the forecast abstains. Existing position maintenance remains active and independent.
- Newly produced expressions and spreads carry the exact `forecastAcceptanceId` and
  `scenarioSetId` that caused them to exist. Offline candidate tools use the explicit
  `RESEARCH_CONTROL_NO_ACCEPTED_FORECAST` lineage rather than borrowing operating authority.
- Added the compact Forecast Acceptance stage immediately below the forecast chart. It displays
  disposition, archetype, total threshold, all five component scores, and reason codes. The dock
  now calls the strategy surface `Expressions`, reinforcing that options express an accepted
  forecast rather than originate it.
- The UI fails closed for old/missing gates: expression and spread counts are zero. It validates
  the published weighted score and requires V1 expression/spread rows to reference the same
  acceptance ID. React never decides acceptance or computes option economics.
- Full Rust workspace tests, strict Clippy, formatting, the 58-test UI suite, typecheck, lint,
  production build, and the unchanged 24-case responsive Playwright suite pass. The running
  market session was not restarted; this producer release is staged for the next clean session.

## 2026-09-17 trader-workstation UI and dual trading palette

- Replaced the wide stack of supporting panels with a workstation layout: bounded mover rail,
  dominant predictive chart, persistent decision inspector, and one tabbed analytical dock. The
  right rail moves below the chart at tablet width and becomes a single column on phones.
- Added a compact forecast header with P(up), P50, 80% interval, regime, one authoritative price,
  and locked-nearest strike controls. Added a portfolio/session strip showing only published open
  count, marked P&L, visible defined risk, and exit/management/data-quality attention.
- Added the persistent decision inspector. It prioritizes selected open-trade maturity, then an
  explicitly selected strategy, then the selected call/put alternatives. Directional edge, EV, expected
  shortfall, risk, Greeks, liquidity, fill uncertainty, and freshness are shown only when present in
  authoritative projection fields; missing economics remain unavailable.
- Replaced scrolling strategy cards with a dense comparison matrix across long calls, long puts,
  and all four vertical families. The operator can rank by balanced score, directional edge, expected
  value, or risk efficiency without creating an order. Unavailable families remain visible and
  modeled probabilities stay explicitly `UNCALIBRATED` when calibration evidence is absent.
- Added a collapsible TastyCast model-detail table exposing published ensemble member, status,
  weight, P(up), expected return, and sigma without recomputing ensemble authority in React.
- Added persistent Light and Dark trading themes. The initial theme follows the operating system
  and the user preference is stored locally. Both themes retain semantic call/favorable, put, risk, warning, actual-price, and
  neutral-forecast colors and preserve read-only/broker-write warnings.
- Added an independent vertical price zoom to the predictive chart. It defaults to the tighter
  `NEAR` domain, supports `TIGHT`, `FIT`, and `WIDE`, resets to the full forecast by clicking the
  scale label, and renders cent-level axis labels whenever tick spacing is below one dollar. Time
  history zoom remains independent, so inspecting cents does not shorten the forecast horizon.
- `TIGHT` and `NEAR` now lock an absolute vertical viewport instead of recentering on each incoming
  forecast. Pointer drag pans the price domain vertically. Pair/symbol/position changes create a
  fresh viewport, and `FIT` explicitly resumes automatic tracking. A regression test advances the
  underlying and forecast while zoomed and proves the axis remains unchanged.
- UI typecheck, lint, production build, all 54 component tests, and all 24 Playwright cases pass.
  Browser coverage exercises desktop, tablet, and mobile layouts plus theme persistence, option
  fans, spreads, open-trade maturity, mover navigation, and fail-closed context switching. The
  running market producer and broker-write state were not restarted or changed.

## 2026-09-17 Performance Update P1 instrumentation and warm recovery

- Added bounded fixed-bucket stage telemetry in `tasty6-platform`. Reports contain count, mean,
  p50, p90, p95, p99, and maximum latency without retaining one sample per event. Linux RSS,
  peak RSS, thread count, queue/backpressure counters, projection-write counters, and
  position-management blocked reasons/duration are published in
  `performance-session-report.json`. Allocation counting is explicitly reported as unavailable;
  no global allocation hook was added to the market hot path.
- Instrumented the continuous session path from journal consumption through event application,
  option-surface maintenance, snapshot/mover/prediction work, ScenarioSet construction, contract
  repricing, vertical generation/evaluation, SIM/position transitions, projection serialization,
  publication, and recovery-tail catch-up. The read-only projection server independently exposes
  bounded REST/file/SSE timing and changed/unchanged counters at `/projection-api/performance`.
- Added compact warm runtime checkpoints. A checkpoint carries the minimum bounded continuation
  state plus an exact source-journal byte offset, source device/inode identity, code version,
  configuration hash, schema, length, and SHA-256. It is atomically published, capped at 256 MiB,
  and refused while SIM/position evidence is waiting for durable commit. Corrupt checkpoints fail
  closed; incompatible checkpoints are skipped and cause an honest cold rebuild.
- Added exact journal seek/resume at a validated frame boundary. New derived run journals remain
  separate after restart; warm recovery does not append into an older evidence run.
- A retained-journal cold/warm smoke consumed 32,939 records on the cold pass, wrote a roughly
  2.1 MiB checkpoint at byte offset 56,009,101, then restored that offset on the next process and
  consumed zero historical records. Both isolated processes exited cleanly in about 1.1 seconds;
  observed RSS in the final report was approximately 21.8 MiB cold and 27.6 MiB warm. This proves the checkpoint
  mechanism on that retained workload, not the `<5 s` recovery SLO under a growing full-session
  production tail.
- Added a contiguous `ContractScenarioMatrix`. Eligible option legs are decoded/repriced once per
  shared ScenarioSet and verticals are composed from cached rows instead of repeatedly repricing
  the same contract for every strike combination. Batch and single-candidate results are covered
  by an equivalence test.
- Projection publication now hashes the serialized authoritative content before writing and skips
  unchanged files. The existing `.partial` + atomic-rename boundary remains intact.
- Corrected the legacy operator-facing SIM provenance label so it is derived from the same
  structured simulation state as readiness/UI logic.
- Added explicit `NORMAL`, `DEGRADED`, and `OVERLOAD` reporting. These modes are observational in
  P1: they do not weaken ingestion, journals, position marks, exits, or risk. The retained stale
  journal smoke correctly reported `OVERLOAD` because source age was many hours old.
- Full workspace tests, formatting, and strict Clippy pass (including corruption, exact-offset
  resume, projection dedupe, matrix equivalence, and structured/human status consistency). A complete
  regular-session performance qualification, maximum-load run, allocation profiler, durability
  benchmark, incremental TastyCast refactor, and asynchronous generation cancellation remain open.

## 2026-09-17 TastyCast V2.0 adaptive conformal intervals

- Added a bounded causal `AdaptiveConformalCalibrator` around the existing regime-aware ensemble.
  It pools only matured outcomes by forecast horizon, retains at most 512 observations per horizon,
  and remains `WARMING` until 30 completed outcomes exist. No forecast can use its own outcome or a
  future outcome.
- Each forecast preserves the raw ensemble quantiles and records the served interval separately.
  Completed outcomes now score raw and served 80%/50% coverage independently, so conformal widening
  cannot hide model undercoverage.
- Active calibration uses the empirical median and 80th percentile of past absolute terminal
  residuals around the ensemble P50. The resulting P25/P75 and P10/P90 bands remain ordered, update
  the complete forecast path, and flow into the existing shared ScenarioSet. Before activation the
  served path remains exactly the raw model path.
- Every forecast records `TASTYCAST_ADAPTIVE_CONFORMAL_V2`, a SHA-256 calibration-state snapshot,
  sample count, activation threshold, trailing raw/served coverage, and calibrated half-widths.
  Forecast identity is rebound to that snapshot, making forecasts with different calibration
  evidence distinguishable even when their market inputs match.
- The sidecar atomically checkpoints `adaptive-conformal-state.json` after matured outcomes and
  validates version and bounds before reuse. A mismatched or malformed checkpoint fails closed.
  Sidecar status reports the bounded calibration observation count.
- The compact TastyCast UI says `Conformal warming N/30` until activation. It then changes the range
  label to `80% calibrated` and shows trailing served coverage plus sample size. Older projections
  without V2 metadata remain runtime-compatible.
- Foundation models, trained boosted/temporal members, online model routing, cross-market tensors,
  price/IV joint paths, and touch/MFE/MAE forecasts remain later challenger phases. No placeholder
  model received authority or nonzero weight.
- Full workspace tests and strict Clippy pass. UI lint/build, 51 component tests, and all 21
  desktop/tablet/mobile browser tests pass. Release binaries are staged for the next scheduled
  session; the already-running SIM session was deliberately not interrupted. A retained real-market
  journal smoke published 12 V2 forecasts and 8 matured outcomes, exposed `WARMING 8/30` for the
  one-minute horizon, persisted a 2.3 KB bounded calibration checkpoint, and retained broker-write
  capability `NONE`.

## 2026-09-17 continuous ScenarioSet → SIM → position → research loop

- The operating UI is now chart-first and compact. The selected symbol's authoritative price is
  shown once in the market header; the redundant Last Price metric card was removed. The predictive
  chart is the first analytical surface and uses a shorter wide-screen geometry. Supporting views
  are retained in one bounded tab dock (`Overview`, `Strategies`, `Spreads`, `Positions`, `Pairs`,
  and `Research`) below the graph, so a normal desktop viewport can show the market context, full
  chart, and current overview without page-length panel stacking. Large tables scroll inside the
  dock instead of extending the entire page; responsive layouts remain stacked on smaller screens.

- The live session engine now publishes fresh, scenario-evaluated verticals directly into
  `spreads[]`. Calibration fields are nullable and remain `null`; every live row is visibly labeled
  `SCENARIO_EVALUATED` / `UNCALIBRATED`. The Spread Lab therefore no longer requires nonexistent
  calibration evidence before it can show modeled SIM structures.
- Added a bounded intraday SIM selector. It only considers direction-matched verticals with fresh
  ScenarioSet authority, positive modeled EV, target-first directional edge, EV/risk of at least 5%,
  liquidity of at least 40, at most $500 defined risk per position, and bounded fill uncertainty.
  It permits at most five concurrent positions, at most $2,000 aggregate defined risk, one open or
  pending position per symbol, and a fifteen-minute symbol cooldown.
- Selected candidates enter the existing deterministic atomic two-leg simulated exchange under
  conservative natural-side fills, explicit slippage, commissions, latency, quote freshness,
  displayed-size participation, a five-second TIF, and no midpoint fabrication. This path has no
  broker adapter and cannot route a real order.
- Reconstructed fills now hand off to the existing position manager. SIM positions receive fresh
  conservative liquidation marks, +30% profit target, -20% stop, fifteen-minute time exit,
  deterministic exit precedence, five-second coalesced maturity history, and repeated current
  ScenarioSet target/stop evidence when the same legs remain available.
- Every symbol projection carries the same bounded portfolio-wide open-position book. Selecting a
  position for another symbol requests that authoritative symbol view, where the trade legs,
  directional path state, mark path, target, stop, and deadline are overlaid on the predictive chart.
- The session engine atomically publishes open SIM symbols into the shared position-pin file, so
  the recorder keeps their option subscriptions even after mover-roster release. Closed positions
  cease to pin the symbol.
- Every simulated exchange transition and position-manager update is appended to per-run
  `simulation-execution.t6j` and `position-updates.t6j` journals. Runtime collections and UI mark
  histories remain bounded. Position decisions run at most once per position/second; durable and UI
  maturity evidence is coalesced to five-second buckets while every action/status transition is
  retained. At the time of this closed-loop milestone warm checkpoint restore was still open; the
  later Performance P1 entry above supersedes that limitation with an implemented, smoke-proven
  exact-offset checkpoint mechanism.
- Cold source replay no longer republishes duplicate mover/prediction evidence. The engine rebuilds
  bounded state, suppresses derived-journal writes until it reaches the five-second live-tail
  boundary, skips obsolete high-frequency quote/trade/Greek ticks outside the retained window while
  preserving summaries and chain/subscription state, rebuilds the fifteen-minute price feature
  window at its actual one-sample-per-symbol/type/second resolution, and warms the selected baseline
  only over the final minute. A measured recovery run verified 317,486
  source records in about forty seconds, skipped 295,355 obsolete ticks, and held every new derived
  journal at its 16-byte header during that phase, eliminating the prior hundreds-of-megabytes
  duplicate-run amplification.
- The Research panel now receives a bounded in-progress session report containing selected,
  filled, completed, win/loss, expectancy, quantile/tail, drawdown, fee, and after-cost P&L fields.
  It is explicitly `LIVE_SESSION_RESEARCH_UNVALIDATED` and has `NO PROMOTION AUTHORITY`.
- The operating projection reports `ACTIVE_SIMULATION_EXECUTION` only when this selector,
  simulated exchange, and position manager are attached, source age is no more than five seconds,
  and cold recovery is complete. Read-only transport may remain connected under its separate
  30-second health threshold while SIM selection stays fail-closed. Broker-write capability remains
  `NONE`.
- The first integrated smoke opened five SIM positions while an older engine was still 20–30
  seconds behind the growing source and persisted 418 MB of tick-frequency position marks. That
  run is preserved as rejected qualification evidence. Its two causes are now fixed by the explicit
  five-second/not-recovering execution gate and the bounded position-decision/persistence cadence.
- A clean post-fix regular-hours smoke then held selection at zero throughout recovery, reached the
  live tail, published 8–60 ScenarioSet-evaluated verticals on fifteen mover views, recorded an
  explicit TIF expiry, and opened two managed/pinned SIM positions from conservative atomic fills.
  After 18 persisted position updates the position journal was 72 KB. This proves the integrated
  handoffs and bounded cadence, but is not a complete-session or performance qualification.
- Workspace tests and strict Clippy pass; UI lint/build, all 49 component tests, and all 21
  responsive browser tests pass. A complete
  regular-session qualification and multi-session calibration remain open evidence gates.

## 2026-09-17 strategy-opportunity ribbon and live vertical evaluation

- Added the authoritative `strategyOpportunities[]` projection. Long calls, long puts, bull call
  debits, bull put credits, bear put debits, and bear call credits are evaluated against the same
  frozen TastyCast-derived ScenarioSet. The browser does not calculate path probabilities, EV, or strategy prices.
- Live read-only option processing now generates bounded vertical candidates from fresh recorded
  quotes and Greeks, evaluates path-first target/stop outcomes after costs, and ranks them together
  with single-leg expressions. Stable strategy keys preserve operator selection across forecast
  vintages; opportunity IDs remain ScenarioSet-specific.
- Added a top Strategy Opportunities ribbon with one best candidate per strategy family and
  operator-selectable Balanced, Direction, EV, and risk-efficiency lenses. Cards show exact legs,
  expiration, directional edge, EV, EV/risk, max risk, liquidity, and authority.
  Clicking a card selects matching chart evidence; it does not create an order.
- Uncalibrated live vertical evidence is labeled `UNCALIBRATED`. It now also populates `spreads[]`
  for the SIM-only Spread Lab, with all calibration fields absent. It remains ineligible for setup
  promotion or live routing.
- The regular-hours read-only service was rebuilt and restarted. Live ARM and AMD views produced
  all six families with one ScenarioSet while SPY correctly remained reference-only because its
  provider Greeks exceeded the strict freshness limit. Browser verification rendered six family
  cards with no runtime-contract error. Broker-write capability remained `NONE`.
- Full workspace tests pass; UI lint/build, 46 component tests, and the 21-case responsive browser
  suite pass. Complete-session freshness/calibration and prediction-driven SIM execution remain
  open gates.

## 2026-09-17 TastyCast ensemble-sidecar update

- Added the independent `tasty6-forecast-sidecar`. It tails the normalized journal with a bounded
  reader and contains no broker, account, order, gate, ARM, or position adapter. Broker-write
  capability remains `NONE`.
- Implemented a causal, deterministic six-member ensemble: prior, momentum, mean reversion,
  alpha/beta state-space, logistic direction, and return regression. Frozen regime-aware weights
  produce 1/5/15/30-minute P10/P25/P50/P75/P90 distributions every 15 seconds.
- Gradient-boosted and temporal members are contractually present but explicitly `UNAVAILABLE`,
  have zero weight, and cannot activate until chronologically validated artifacts exist.
- Forecast IDs bind symbol, decision time, source snapshot, ensemble version, and config hash.
  Immutable `forecasts.t6j` and delayed `forecast-outcomes.t6j` preserve evidence; outcomes score
  Brier, log loss, return error, interval coverage, quantile loss, and approximate CRPS.
- Storage is bounded by the authoritative primary/top-bottom focus file, one sample per
  symbol/second, 2,100 samples/symbol, a 15-second full-ensemble cadence, and compact journal
  payloads that omit deterministically reconstructable UI path points.
- The continuous session engine attaches only fresh, symbol-matched TastyCast evidence and publishes
  `AVAILABLE_UNVALIDATED_ENSEMBLE`. The React runtime contract validates ordered paths, probabilities,
  timestamps, member status, and weights summing to one before rendering.
- Added the TastyCast operating panel with four horizons, P(up), P50, 80% range, model agreement,
  regime/confidence, quality, source age, and an explicit uncalibrated/no-edge warning. The main
  predictive chart uses the ensemble's five-minute cone.
- Unit tests, strict Clippy, UI lint/typecheck/component tests, production UI build, retained-journal
  smoke, journal verification, live production attachment, and the full 21-case responsive browser
  suite pass. In the focused-roster sample the sidecar was about 6 MB RSS; recorder, sidecar, and
  session engine totaled about 253 MB process RSS. Additional cgroup memory was reclaimable file
  cache from active journal I/O rather than sidecar heap retention.
- This is a complete operational TastyCast v1 implementation, not evidence of predictive edge.
  Multi-session calibration, chronological holdout, and trained-model promotion remain evidence
  gates rather than unfinished runtime wiring.

## 2026-09-17 morning-session readiness audit

- Added an independent simulation-capability field to the authoritative projection and a visible UI
  badge. `executionMode=SIM` is now explicitly insufficient to claim an active simulated-order loop.
- The continuous session engine publishes `OBSERVATION_ONLY_NO_ORDER_LOOP`; the UI renders
  `SIM ENGINE OFFLINE`. Finished-session evidence with a position journal is labeled
  `REPLAY_SIMULATION_EVIDENCE`.
- Added `sim-morning-readiness.sh` with separate infrastructure and strict execution gates. The
  infrastructure gate passes; the strict prediction-driven simulation gate correctly remains
  blocked.
- Installed and enabled `tasty6-market-session.timer`, scheduled weekdays at 08:15
  America/Chicago. It runs for seven hours, starts no ARM or live gateway, and retains broker-write
  capability `NONE`. The obsolete dated 2026-09-16 qualification timer is disabled.
- Rebuilt all release binaries and passed a final 100-second production/keyring smoke using the exact
  scheduled path: 411 raw records, 850 normalized records, twelve bounded SPY contracts, zero local
  gaps, zero malformed records, and healthy journals. The engine persisted 1,330 prediction
  dispositions and 620 predictions, published and archived seventeen focused symbol views, and left
  a five-point unvalidated SPY forecast in the default operating view.
- This makes tomorrow's data/mover/forecast observation path operationally prepared. It does not
  make prediction-driven intraday simulated trading ready; the continuous option/ScenarioSet,
  candidate, simulated-exchange, and position-manager bridge remains the blocking integration.

## 2026-09-16 open-trade maturity UI update

- The predictive chart now gives a selected open position visual priority over the unrelated
  auto-scanned call/put comparison. It overlays the position's atomic BUY/SELL strike levels,
  actual after-cost return-on-risk trail, entry/current marks, and exact target/stop thresholds on
  the single underlying forecast.
- A new maturity strip shows source, structure, manager action, open P&L, return on defined risk,
  elapsed/time-stop progress, target-before-stop, stop-before-target, directional edge,
  and a probability-history sparkline. Scenario metrics render only when an authoritative producer
  supplies authority and timestamps; missing evidence says `Awaiting position ScenarioSet updates`
  and is never inferred in the browser.
- Position rows are click/keyboard selectable. Default selection prioritizes `EXIT_REQUIRED`, then
  `MANAGEMENT_BLOCKED`, then other open positions for the selected symbol.
- New position-manager updates include the exact immutable policy applied to each mark. Replay
  management coalesces marks into five-second buckets and keeps at most 120 observations per
  position (ten minutes), replacing the prior latest-only output without storing every market tick.
  The UI projection independently caps and validates ordered history.
- The current continuous engine does not yet re-evaluate an open position through a new ScenarioSet,
  so production directional path history remains absent until that authoritative stage is connected.
  Existing older journals remain compatible and simply lack the new optional evidence.
- UI lint/typecheck, all 34 component tests, production build, and all 21 desktop/tablet/mobile
  browser tests pass. Position/replay Rust package tests pass. Broker write remains `NONE`.

## 2026-09-16 continuous read-only session-engine update

- Added `tasty6-session-engine`, a broker-write-free process that follows complete frames from a
  growing normalized journal, rebuilds snapshots in bounded memory, runs the mover/tracking engines,
  declares baseline model × horizon prediction dispositions, and atomically publishes focused
  per-symbol UI projections for the existing SSE transport.
- The worker retains at most 15 minutes of one-second price samples per configured symbol for
  prediction and evaluates each focused symbol at most once per prediction tick. The separate UI
  projection retains the latest observation in each one-second bucket for a rolling ten-minute,
  601-point maximum window. A bursty quote feed therefore cannot consume the visible history in a
  few seconds. Every restart uses a distinct derived journal directory, preventing duplicate
  evidence from being appended to an earlier run.
- Fresh output is labeled `HYBRID_READ_ONLY`, PROD, and SIM; data older than 30 seconds degrades to
  `STALE`. Broker-write capability is always `NONE`, the gateway remains `UNAVAILABLE`, and the
  engine contains no broker client, ARM endpoint, or order path.
- Two controlled runs against the 857-event real production smoke journal each rebuilt 1,296 mover
  observations, 1,440 explicit prediction dispositions, 632 predicted observations, eight focused
  views, a five-point SPY forecast, and twelve exact reference-only SPY strikes. Modeled contracts,
  spreads, and positions remained empty because no fresh ScenarioSet authority existed. The two
  runs used separate journal directories, proving restart isolation.
- The launcher then passed bounded 60- and 90-second end-to-end production-data runs. The 90-second
  run captured 385 raw and 761 normalized records with zero malformed frames, crossed quotes,
  timestamp regressions, stale windows, disconnects, reconnects, or local sequence gaps. The engine
  consumed all 761 normalized events, emitted 972 mover observations, declared 180 prediction
  dispositions, retained 84 predictions, and published a five-point SPY forecast over 69 bounded
  actual-price points plus twelve exact chain references. Both source journals verify.
- Clean shutdown now forces one final atomic projection with `STALE`, `DISCONNECTED`, gateway
  `UNAVAILABLE`, and broker-write capability `NONE`. The current browser is displaying that honest
  final projection rather than falsely claiming the stopped bounded test is still connected.
- Root mover cards and per-symbol detail files now share the same producer run. Every mover exposed
  by the root projection receives a same-session detail projection, while prediction generation
  remains restricted to the admitted/pinned focused roster. This prevents a current mover click
  from opening an older same-ticker artifact.
- The 90-second recursive storage report accounts for 30,844,764 bytes: 26,849,255 raw source
  evidence, 1,746,802 audit evidence, 2,246,600 rebuildable projections, and 2,107 log/status bytes.
  This qualifies the bounded closed-market smoke only; it is not a regular-session storage estimate.
- The recorder now accepts an atomically published position-pin file and reloads it on each mover
  frame. It supports `symbols[]`, a string array, or non-closed rows from `positions[]`; configured
  missing or malformed input fails closed. The remaining gap is an active position manager that
  continuously writes real open-position lifecycle changes into that file.
- Added `run-read-only-market-session.sh` to launch one production read-only recorder and the
  session engine together. It initializes the shared pin contract and publishes into the running
  UI without starting ARM or the live gateway.
- Ordinary raw retention is now 3 days, normalized/canonical retention 14 days, and rebuildable
  projections 7 days. Long-term raw replay is limited to at most twenty explicitly selected golden
  sessions with manifest, SHA-256, and replay-restore checks. The policy remains dry-run and does
  not delete existing evidence automatically.
- Full workspace tests and strict Clippy pass after this change. UI typecheck, lint, 32 component
  tests, 18 responsive browser tests, and production build also pass against the new projection contract. The live-read-only
  producer is now real-feed smoke-exercised, but a complete regular-session combined run remains an
  open qualification gate.

## 2026-09-16 dynamic-mover and streamed-UI update

- `tasty6-recorder` now defaults to an in-process `MoverEngine → DailyMoverTracker → option
  hydration → OptionSubscriptionManager → DXLink delta` path. Canonical feed events are forwarded
  to discovery only after durable normalized-journal append; the bounded observer applies
  backpressure instead of dropping decisions.
- Admission obtains the underlying quote and detailed chain through read-only tastytrade REST.
  The still-unparsed responses return to the single recorder owner and are captured raw before
  parsing, bounded contract selection, reference evidence, or subscription mutation. Selected roots
  refresh every 900 seconds by default; REST tokens refresh before expiry; reconnects retain the
  latest complete option subscription.
- A 95-second real production/overnight smoke captured 416 raw records and 857 normalized events
  across 45 validated discovery symbols and twelve initial SPY options: 688 quotes, 89 trades, 57
  summaries, and 12 Greek events. It recorded zero malformed frames, crossed quotes, timestamp
  regressions, stale windows, disconnects, reconnects, or local gaps. No mover met the persistent
  admission rule during this short closed-market sample, so regular-session rotation is not yet a
  qualified claim.
- `tasty6-projection-server` now provides a loopback-only read-only REST/SSE boundary on port 4175.
  It evaluates at 250 ms, SHA-256 coalesces unchanged projections, bounds symbol paths, and rejects
  Normal/Extended, SIM/LIVE, or PROD/CERT requests unless the selected projection echoes that exact
  context. It cannot activate live mode or submit an order.
- The React application performs one initial same-origin load and then consumes runtime-validated
  `projection` events instead of polling JSON every two seconds. Vite proxies the stream on the UI's
  origin; the projection and UI systemd services are active and dependency ordered.
- Remaining evidence gates are a full regular-session combined dynamic-rotation/session-engine run,
  a real position-manager pin producer, and fresh-Greek coverage across horizons. Current option
  forecasts remain unavailable rather than synthetic. Broker write remains `NONE`; the ARM and
  live-gateway services are inactive.

## 2026-09-16 option-authority and storage-control update

- `ScenarioSet` is now an immutable identified artifact with prediction, snapshot, symbol, decision
  time, horizon, configuration hash, causal generation time, and underlying/volatility/repricing/
  fill versions. Every compared candidate consumes the same frozen scenario population; mismatched
  identity, lineage, or grids fail closed.
- Fresh option evidence can now produce the UI's complete paired `contracts[]` contract: after-cost
  target-before-stop probability, expected P&L/return, weighted P10–P90 P&L paths,
  Greeks, liquidity, quote/Greek ages, authority, and model/cost/scenario versions. Stale research-
  only evidence is rejected from current UI authority rather than
  being inferred from a shorter horizon.
- `tasty6-option-model --contracts-ui-output` and `tasty6-replay project-ui --contracts-json` form
  a lineage-checked bridge, and the complete simulation script wires it. Existing retained sessions
  still publish no modeled contracts because their option evidence is absent or stale.
- The continuous session engine now also maintains bounded causal option histories (96 quote/Greek
  observations per currently subscribed contract), removes released roots, and projects a call/put
  pair only when both sides pass the existing 10-second quote and 75-second Greek limits at the
  forecast decision. It stratifies the TastyCast five published quantiles into one immutable
  twenty-path ScenarioSet and publishes
  all eligible contracts with one shared prediction/snapshot/ScenarioSet lineage. The corrected
  release binary replayed today's production journal and produced twelve contracts each for COST,
  HOOD, NFLX, and NVDA; every symbol named exactly one ScenarioSet, quote ages were 0–4 seconds,
  Greek ages were 3–36 seconds, and fan quantiles were correctly expressed as return-on-debit.
  This is integration evidence only; outputs remain uncalibrated, simulation-only, and broker-write
  `NONE`.
- The option subscription manager now enforces 20 roots × 12 contracts, emits minimal add/remove
  deltas, preserves open-position pins, applies DXLink changes without resetting the feed, journals
  accepted changes, and reconnects with current state. The recorder is now connected in-process to
  `DailyMoverTracker`; regular-session rotation remains unqualified rather than unimplemented.
- `tasty6-journal session-report` recursively inventories and SHA-256-checks session files without
  following symlinks, classifies source/audit/rebuildable/unclassified bytes, and supports per-event,
  minute, symbol, and contract denominators. The complete pipeline emits this report automatically.
- The tastytrade broker adapter now independently requires one atomic two-leg equity-option order
  for both dry-run and submission. One-leg, unequal-quantity, duplicate-symbol, same-action, and
  nested leg-by-leg order containers fail closed. The exact `Trade-` ARM safeguard remains unchanged.
- Current verification: 15 journal tests, 33 market tests, 12 option tests, the complete Rust
  workspace check, UI typecheck, and all 32 UI tests pass. This is implementation evidence, not a
  profitable-strategy or live-capital acceptance result.

## 2026-09-16 bounded forecasting correction

- The mover engine now coalesces feed activity to one sample per symbol per second, retains 30
  minutes for the 15-minute current/prior comparison, and uses previous close plus one session
  anchor instead of retaining a session of ticks.
- Full-universe ranks run every 30 seconds; durable mover output contains only the top 10 gainers
  and top 10 decliners per window. `tracking.t6j` preserves causal daily roster admission/release
  evidence, and the current detailed roster is capped at exactly 10 up + 10 down unless open-position
  pins are present.
- On the retained broad-market replay, mover output fell from the aborted 7.53 GB journal to 28 MB.
  The corrected run evaluated 56,376 observations, persisted 12,949 focused observations, ended with
  20 tracked symbols, and used 38,464 KiB peak RSS. A second run produced the same ranking hash
  `228a9fff81022c25c4d2e399e744cde103ed0fea5ec0e2dda9c92781d04719c2`.
- Roster-gated AMD forecasting declared all 2,640 configured dispositions with zero missing, used
  25,616 KiB peak RSS, and recorded 90 `INELIGIBLE_NOT_IN_ROSTER` observations. There were zero
  predicted dispositions before admission or during the observed release interval.
- Whole-file artifact hashing and unbounded record-ID indexes were removed from qualified hot paths.
  File hashing is now 64 KiB streaming, replay reconstruction can retain only requested underlyings,
  and price/label inputs are one-second causal samples.
- The UI independently enforces a maximum of 10 gainers and 10 decliners. The full Rust workspace,
  strict Clippy, UI typecheck/lint, all 31 UI tests, and production frontend build pass. Broker write
  capability remains `NONE`; the exact `Trade-` ARM safeguard is unchanged.
- The complete bounded SPY evidence pipeline also passes end to end: 12,000/12,000 prediction
  dispositions, 29,961 candidate evaluations, 4,824 simulation orders, 4,799 fills and positions,
  4,539 policy exits, and 74,763 research-ledger observations. The mover journal is 5.5 MB and the
  compact latest-position journal is 15 MB. The process stayed below the 512 MiB acceptance ceiling
  at 493,128 KiB peak RSS. Its option authority correctly remains
  `BLOCKED_UNTRUSTED_OPTION_INPUTS`; no setup was promoted and broker write capability stayed absent.
- The multi-mover run completed for all 21 symbols admitted at some point during the session, while
  the current operating view remains exactly 10 gainers plus 10 decliners. It declared 55,440
  prediction dispositions with zero missing (50,103 predicted, 252 abstained, and 5,085
  explicitly ineligible),
  retained 4,485 roster-gated decisions, and produced checksum-verified per-symbol detail views plus
  the aggregate AMD view. All 18 responsive browser tests pass against that honest projection; it
  displays no synthetic option or position data while those same-lineage stages are unavailable.
- A follow-up storage audit removed whole-file manifest hashing, whole-archive decompression,
  session-sized writer ID indexes, unbounded recorder payload-digest retention, and whole-file JSONL
  ingestion from operational paths. A real 483,193,208-byte journal finalized and SHA-256 verified
  with 17,700 KiB peak RSS. The streaming research projector regenerated all 74,763 observations
  with the exact retained SHA-256
  `66f3e98f0720041b2c4a4e6110f5449e034c35f3b7501407c9dfac1a9a7ea855` at 29,056 KiB peak RSS.
- Obsolete failed memory-amplification evidence and generated browser reports were permanently
  removed. Byte-identical replay A/B journals now use hard links while retaining both qualified
  paths and unchanged checksums. Reproducible debug build output was cleared; release binaries,
  recordings, qualification evidence, published UI artifacts, and credentials were preserved.

## 2026-09-16 implementation closure update

- **Broad real-market checkpoint completed:** frozen production data replayed 533,167 canonical
  events into 1,546,128 immutable mover observations. The Build 4 stream declared all 2,805
  configured observations with zero missing: 2,727 predicted, 48 abstained, 30 ineligible, and all
  2,727 predictions linked to causal mover context.
- **Broad option/simulation evidence:** 171 narrowly bounded `RESEARCH_ONLY_STALE` option frames
  produced 8,622 evaluated two-leg candidates and zero promotion-eligible candidates. The diversified
  execution slice opened 1,368 simulated orders, reconstructed 1,363 fills, recovered all 1,363
  positions, made 2,242,040 management decisions, and persisted 191 policy exits.
- **Broad research result:** all 191 completed simulations lost after modeled costs; expectancy was
  `-$10.54` per completed trade and total after-cost P&L was `-$2,013.40`. That is evidence against
  promotion, not an error or a reason to hide the experiment.
- **Daily operating roster:** the retained roster contains INTC, AMD, and ORCL from the up side and
  COP, HOOD, and COIN from the down side. Six same-origin detail projections were generated and the
  browser now proves every visible mover is navigable. The current suite is 30 unit/component tests
  and 18 responsive browser tests.
- **Retained evidence:** compact reports and the primary projection are checksum-verified under
  `data/qualification/full-stream-checkpoint-20260916/`. The complete 5 GB temporary evidence chain
  also passed Build 9 bundle verification with zero missing observations and reconstructable P&L.

- **Real full-stream checkpoint:** a frozen regular-session prefix produced 3,540 declared
  predictions with causal mover lineage across every configured 30-second decision frame, 315
  usable option frames, and 17,052 fully evaluated two-leg candidates. Option inputs were explicitly
  `RESEARCH_ONLY_STALE`; therefore all 17,052 remained promotion-ineligible and no setup or live
  order was created.
- **Bounded simulation policy:** the complete candidate ledger remains exhaustive, while execution
  opens at most eight diversified research experiments per decision frame. The checkpoint opened
  2,520 orders, reconstructed 2,517 fills, rejected two crossed quotes explicitly, and evaluated
  5,089,526 position decisions in 40.30 seconds. It produced 1,217 policy exits and retained one
  latest auditable state per position instead of hundreds of megabytes of redundant HOLD events.
- **Research truthfulness:** only closed positions count as completed trades. The checkpoint's 1,217
  closed simulations had negative after-cost expectancy (`-$17.97` per completed trade), so the
  correct result is no promotion. Candidate-only rows no longer misreport fill uncertainty as
  realized slippage or fees.

- **Build 5:** immutable delayed outcomes, pending/invalid separation, Brier/log-loss/direction/MAE,
  quantile coverage, and calibration buckets are implemented in `tasty6-label`. The retained short
  session correctly produced 93 pending outcomes rather than inventing labels.
- **Build 6 causal bridge:** `tasty6-option-model` now reads the immutable Build 4 prediction
  journal, selects a prediction early enough to preserve its complete future horizon, reconstructs
  the exact option surface at that decision time, estimates causal realized variance, and emits a
  frozen scenario/candidate input only with at least two fresh calls and two fresh puts. Scenario
  fills now distinguish selling long legs from buying back short legs.
- **Candidate ledger:** generated, filtered, selected-for-simulation, and generator-rejected
  candidates persist as immutable events using the actual decision timestamp. Output artifacts are
  non-overwritable.
- **Build 8 closure:** completely filled Build 7 executions convert automatically into lineage-
  complete positions, persist to an immutable recovery journal, reconstruct identically, and can be
  replayed through target/stop/invalidation/time/expiration/risk management using conservative
  bid/ask liquidation marks. A measured 500-position, 50,000-update soak passed with per-position
  p95 `0.004100 ms` on this host; this is not a substitute for the remaining end-to-end latency
  measurements.
- **Builds 9–10:** `scripts/run-complete-simulation-pipeline.sh` now executes the complete
  non-routing evidence chain and verifies every required artifact checksum. `tasty6-research-project`
  exposes declared predictions, generated candidates, rejected/abstained evidence, and simulated
  selections as separate populations before metrics are calculated. Research metrics now include a
  deterministic standard error and 95% expectancy interval, P05/P25/median/P75/P95 outcomes,
  expected shortfall at 5%, total defined risk, and return on defined risk in addition to the base
  expectancy/win-rate/drawdown/cost evidence; older retained reports remain readable.
- **Builds 11–16:** the immutable validated-setup registry, promotion policy, shadow gate,
  qualification verifier, isolated human-confirmed gateway, exact `Trade-` ARM API, broker dry-run /
  reconciliation / unique-external-ID adapter, simulation-live twin analysis, governed fill-policy
  evolution, and one-dimension automation approval checks are implemented. The final hardening pass
  additionally rejects unpublished/terminal registry transitions, non-finite qualification samples,
  incomplete market/portfolio gate dimensions, tickets that are not defined-risk or quantity-bounded,
  and live requests without a separate expiring operational approval. Every accepted submission now
  carries a pre-live snapshot/prediction/candidate twin seed. A read-only production reconciliation
  now hashes open orders, positions, and balances, and the live-position projector publishes external
  broker positions only as `MANAGEMENT_BLOCKED` until lineage and an exit policy are assigned. The
  2026-09-16 production check reached all three account endpoints and found zero open broker
  positions; no order endpoint was called. Automation remains off.
- **Build 15 comparison completeness:** twin reports now compare fill, slippage, fees, exit value,
  terminal order state, P&L, and latency. A comparison is complete only when all dimensions and the
  original fill/cost policy versions are present; otherwise an incident ID and reason are mandatory.
- **Build 12 lane isolation:** nine explicit bounded lane kinds now reserve capacity independently.
  Market, journal, position, risk, and snapshot lanes return fail-closed backpressure and never
  discard committed work. Only prediction, option-scenario, research-projection, and UI lanes may
  replace an older queued generation for the same key, with separate accepted/replaced/dropped/
  backpressure counters. Isolation, critical no-drop behavior, and obsolete-generation coalescing
  have regression tests; the closing full-session qualification still owns empirical SLO acceptance.
- **UI:** the replay exporter attaches real Build 6 authority, real Build 8 managed positions, the
  immutable Build 10 report, and explicit stable wire enums. The Open Positions table excludes
  closed records and renders at most 100 rows initially. The running projection shows the real
  unvalidated SPY forecast, 1,300 open simulated positions, 1,217 retained closed records,
  `BLOCKED_UNTRUSTED_OPTION_INPUTS`, negative after-cost research evidence, and broker write
  capability `NONE`; no fixture fallback exists. Runtime validation rejects internally inconsistent
  research totals.
- **Storage hardening:** snapshot persistence is compact rebuild evidence rather than a full symbol
  map per event. The retained 7,359-event session fell from 922 MB to 11 MB of snapshot evidence
  while preserving its downstream hash.
- **Current empirical gate:** a read-only production recorder is actively capturing the complete
  2026-09-16 regular session. Builds 1–6 and the full pipeline remain empirically unaccepted until
  that session closes and the qualification/pipeline reports pass. No setup is promoted and no live
  order has been submitted.

## Daily Tracking Roster and Position Monitor — Foundation implemented

- **Mover rotation:** a deterministic `DailyMoverTracker` selects ten persistent session gainers
  and ten persistent session decliners, applies a five-minute minimum hold and rank-20 retention
  hysteresis, and resets non-position selections from the tastytrade `open-at` trading-session date.
- **Position protection:** open-position symbols are permanent roster pins until the position source
  removes them; pins survive rank loss and daily rollover and may expand the bounded roster.
- **Executable artifact:** `tasty6-movers compute` writes an authoritative `tracking-roster.json`
  with admitted, released, and current entries. Detailed runtime option-subscription hydration is a
  later integration gate and is not claimed by this artifact.
- **Position UI:** the authoritative projection now has a typed `positions[]` contract and a separate
  availability state. The Open Positions panel has isolated SIM/LIVE populations and visibly reports
  empty or unreconciled state. Replay publishes no fabricated positions; LIVE remains locked.
- **Evidence:** the retained 7,452-observation premarket stream selected INTC, AMD, and MU on the up
  side and USO and ADBE on the down side under the persistence rule. All workspace Rust tests and
  strict Clippy pass; UI lint/typecheck, 30 tests, production build, and 18 browser suites pass.
- **Specification:** see `docs/daily-tracking-and-positions.md`.

## Build 8 Position Manager — Implemented and exercised, upstream acceptance pending

- **Engine:** the new `tasty6-positions` library evaluates after-cost profit targets, stop losses,
  signal/price invalidation, time exits, expiration risk, and portfolio-risk exits under immutable,
  versioned policies. Signed entry/close cash flows support debit and credit positions consistently.
- **Precedence:** portfolio risk → stop → invalidation → target → expiration → time → hold. The same
  mark cannot produce ambiguous competing actions.
- **Health behavior:** stale, disconnected, unavailable, or over-age marks fail closed as
  `MANAGEMENT_BLOCKED`; future-timestamped marks are rejected. Neither path creates a fictional fill.
- **Source separation:** SIM exits close automatically at the supplied conservative mark. LIVE exits
  become `EXIT_PENDING` proposals and explicitly require an order-bound `Trade-` ARM lease; this
  component has no broker adapter or write capability.
- **Executable:** `tasty6-positions evaluate` writes a deterministic report and refuses overwrite.
  The committed profit-target fixture produced an `$80.00` after-cost SIM profit, `32.26%` return on
  risk, `PROFIT_TARGET`, and `AUTO_EXIT_SIMULATION`.
- **UI:** each authoritative position can now show manager action, exit trigger, policy version, and
  return on risk. Empty replay remains explicit and contains no fabricated position economics.
- **Evidence:** five policy-engine tests pass alongside all workspace tests and strict Clippy. UI
  lint/typecheck, 30 tests, and production build pass. Release SHA-256:
  `abbadb1a409f1931588c8bad7e294591269b0fd3e3f29bc194ca6d2ac44f1128`.
- **Closure evidence:** Build 7 fills now create positions automatically. Position creation and
  management are journaled and reconstructable; the bounded full-stream checkpoint managed 2,517
  positions, made 5,089,526 deterministic decisions, and persisted 1,217 closed outcomes plus one
  latest auditable state for every remaining position. The separate 500-position/50,000-update soak
  met the position-engine target.
- **Gate status:** **IMPLEMENTED / NOT ACCEPTED UPSTREAM**. Final acceptance still depends on the
  retained complete-session chain and an independent replay of the resulting accounting evidence.
  Live broker reconciliation is deliberately a Build 14 responsibility, not a Build 8 prerequisite.
  See `docs/position-manager.md`.

## Build 7 Simulated Exchange — Implemented on real market spine, acceptance pending

- **Real/sim boundary:** `tasty6-recorder` remains the single read-only tastytrade/DXLink owner.
  `tasty6-sim-exchange` tails its growing normalized journal and has no broker credentials or order
  capability. REAL and replay modes enter the same exchange interface; only execution is simulated.
- **Order lifecycle:** explicit `CREATED`, `SUBMITTED`, `ACKNOWLEDGED`, `PARTIALLY_FILLED`, `FILLED`,
  `REJECTED`, `CANCEL_PENDING`, `CANCELLED`, and `EXPIRED` transitions use the core transition rules.
- **Fill model:** multi-leg spreads are atomic; buys use ask plus slippage, sells use bid minus
  slippage, limits are side-aware, displayed liquidity is participation-capped, and latency, partial
  fills, commissions, fixed fees, quote movement, missing legs, freshness, and TIF are versioned.
  Midpoint fills are never used.
- **Fail-closed market authority:** REAL mode requires tastytrade DXLink origin and a healthy
  connected/authorized/subscribed stream. Provider quote-side timestamps are preferred. Because the
  production Quote time/sequence fields are zero, a fallback qualifies only the second, later,
  changed update for the exact symbol and labels it `OBSERVED_LIVE_DXLINK_UPDATE_RECEIVE_TIME`.
  Initial cached snapshots and unchanged repeats cannot fill.
- **Persistence/recovery evidence:** every state/fill is an immutable event. The executable re-reads
  its completed journal and reconstructs order state, quantities, signed entry cash flow, fees, fill
  IDs, and candidate/prediction/mover/snapshot lineage before publishing its report.
- **Build 6/8 bridge:** `spread_order_request` converts one atomic `SpreadCandidate` into one atomic
  simulated order. Reconstructed fills expose exactly the cash-flow and lineage inputs required by
  the Position Manager.
- **Production evidence:** regular-session run `live-sim-20260916T134231Z-SPY` consumed 7,359
  events, qualified 3,228 changing live quote updates, rejected 58 initial/nonqualifying quotes, and
  filled one simulation-only SPY 759/760 call debit spread. Its conservative $0.51 debit plus $1.40
  fees produced a $52.40 simulated cash outflow. Normalized source SHA-256 is
  `52d20503b0bff2f3abe13532829ff13a9b0b5edc6d2e774d9cd5637144e24c29`; execution journal SHA-256
  is `77048dd0b4d6728561565b103fdeced4ccea6089e4e9cacd169d80c3fdfc1d90`; and exact release
  executable SHA-256 is `bb3838179ea8da6ac0fa49de741449d6e0d165582b94c1d3f3608a4ea363c32f`.
- **Quality evidence:** 97 Rust library tests and 8 executable tests pass with strict workspace
  Clippy. Build 7 tests cover conservative spread fills, partial fills, limit expiry, stale/missing
  legs, rejection, cancellation, atomic Build 6 conversion, growing-journal consumption, and
  persisted reconstruction.
- **Gate status:** **IMPLEMENTED AHEAD / NOT ACCEPTED**. The real-market full-fill path is qualified,
  partial/cancel/expiry behaviors are fixed-policy tested, and automatic Position Manager handoff is
  exercised by the full-stream checkpoint. An accepted Build 6 candidate and retained complete-
  session evidence remain after upstream acceptance. See
  `docs/build-7-runbook.md`.

## Build 0A — Passed

- **Recorded:** 2026-09-16T00:15:02Z
- **Artifact:** `tasty6-validate verify`
- **Evidence:** 15 core tests passed; workspace formatting and strict Clippy passed; the validation CLI confirmed configuration, permissions, event round trips, lifecycle transitions, live ARM requirements, and required ADR presence.
- **Dependency satisfied:** ADR-0003 was accepted before Build 1 implementation began.

## Build 0B — Passed

- **Recorded:** 2026-09-16T00:15:02Z
- **Artifacts:** `tasty6-journal verify|dump|finalize|archive|restore|retention-dry-run`
- **Evidence:** The original 7 journal/ledger tests passed in addition to the core suite; strict Clippy passed. Build 1 subsequently added encoded-frame-limit and durable-batch tests, bringing the journal suite to 9 tests.
- **Verified behavior:** append/read/reopen, duplicate suppression, truncation and corruption detection, schema rejection, idempotent SQLite projection reopening, byte-identical Zstandard archive restoration, and non-destructive retention selection.
- **Storage ADRs:** ADR-0004 through ADR-0008 and ADR-0012 are `ACCEPTED`.

## Build 1 — In progress

- ADR-0003 is `ACCEPTED`: tastytrade production provides live market data through OAuth2, REST reference data, and DXLink.
- GNOME Secret Service provides environment-specific `prod` and `cert` credential bundles under `io.chainhunter.tastytrade`; secrets and transient tokens remain memory-only.
- Production read-only OAuth, quote-token, SPY option-chain, and market-snapshot probes returned HTTP 200 without printing or persisting credentials.
- **Implemented artifacts:** `tasty6-recorder`, `tasty6-raw-summary`, and `tasty6-session-audit`.
- **Implemented behavior:** exact raw capture before parsing, Base64-efficient framed persistence, canonical lineage, authoritative option streamer symbols, bounded nearest-expiration selection, schedule-aware stale detection, compact batched-row normalization, reconnect health events, start/end session snapshots, persisted integrity summaries, and restart-safe append.
- **Production smoke evidence:** `build1-final-smoke-20260915` recorded SPY plus 8 option contracts with 17 raw records, 44 canonical records, 35 decoded feed events, zero local gaps, zero malformed feed frames, and zero orphaned canonical events. Both journal checks passed.
- **Restart evidence:** two consecutive processes appended to `build1-restart-proof-20260915`; the final journals verified with 37 raw and 91 canonical records.
- **Quality evidence:** 42 Build 1 library tests pass (15 core, 9 journal, 18 market), 3 session-audit acceptance tests pass, every executable test target passes, and strict workspace Clippy passes. Disconnect and successful reconnect transitions are both persisted and counted. The market suite covers extended-hours `last-ext` preference and broker-reported overnight eligibility.
- **Reproducibility evidence:** recorder events identify the exact producing executable as package version plus the runtime SHA-256 binary fingerprint. The final production service preflight persisted and audited `0.1.0+sha256:7bc4c1e172cc969a33d2d0685d0a068882de84eeb2a09a846c66b150206cb708` without lineage divergence.
- **Unattended qualification evidence:** the exact persistent user-service execution context successfully completed read-only production/keyring preflights on 2026-09-15. `tasty6-qualification-20260916.timer` is enabled and scheduled for 2026-09-16 08:25 America/Chicago. Its service uses `TimeoutStartSec=infinity`, user lingering is enabled, NTP is synchronized, AC suspend is disabled, and 94+ GiB is free. It invokes `scripts/qualify-build1-session.sh` for the complete 24,000-second window. The wrapper enforces a single-process lock and minimum free space, freezes the exact release tools and wrapper into the session bundle, and then produces a machine-readable acceptance report, verified manifests, and relative-path data/toolchain checksums. Its relocatable failure path was exercised under the same user-service context and correctly refused success manifests and the final atomic completion marker. After that marker records PASS, the wrappers automatically chain Build 2A, Build 2B, and then Build 3 qualification; no downstream gate can run first.
- **Historical closed-market production preflight:** recorder `0.1.0+sha256:7bc4c1e172cc969a33d2d0685d0a068882de84eeb2a09a846c66b150206cb708` authenticated from GNOME Secret Service, queried the production session/quote/chain APIs, obtained a DXLink quote token, selected two bounded contracts, and completed an 8-second read-only stream. The audit recorded 21 raw records, 24 canonical records, 15 market events, zero local gaps, zero malformed payloads, zero orphaned events, zero disconnects, and healthy journals.
- **Current scheduled release:** recorder SHA-256 `b3a6d5412b18af14206210de62c5a57b1e094446e07eb81f4d91144af1e06051` includes recorded equity trading metadata, the documented extended-hours `last-ext` reference, `overnight-trading-permitted` enforcement, authoritative streamer-symbol selection, provider source-time fields for option freshness, closed-session exclusion of zero-DTE contracts, and the global permission invariant that broker writes require ARM. The complete readiness audit passed with this release before the scheduled session run.
- **Provider limitation:** DXLink does not expose a global source sequence in this subscription contract. The acceptance audit therefore proves losslessness at the recorder acquisition boundary (contiguous local transport sequence, durable raw-before-normalized capture, explicit disconnect/reconnect transitions) and reports provider sequence availability as `unavailable` rather than claiming an unverifiable upstream guarantee.
- **Gate status:** **PENDING**. Short production captures correctly fail `--require-complete-session`. A capture spanning the tastytrade-reported regular open through close must pass the runbook audit before Build 2A can be accepted.

## Build 2A — Implemented ahead, acceptance blocked by Build 1

- **Authorization boundary:** implementation and smoke testing proceeded at the user's direction; the master acceptance order is unchanged. Build 2A cannot pass until Build 1 produces a verified complete-session marker.
- **Artifacts:** `tasty6-replay raw`, the `tasty6-replay` library, incremental journal reads, `scripts/qualify-build2a-replay.sh`, and `docs/build-2a-runbook.md`.
- **Implemented behavior:** raw broker records pass through the adapter, normalizer, immutable snapshot builder, canonical journal, and snapshot journal. Replay supports 1x, 5x, 10x, 50x, MAX, and STEP plus duplicate, drop, delay, reorder, disconnect, corruption, and restart faults.
- **Timestamp invariant:** injected delay and replay pacing are operational only. Captured receive timestamps are preserved and delivery time never enters events, snapshots, or golden hashes.
- **Scale behavior:** ordinary replay and all faults except arbitrary reordering use bounded-memory streaming with 512-record durable batches. Arbitrary reorder tests use the explicit buffered path because swapping distant records can require retaining an unbounded interval.
- **Durability behavior:** output directories are configuration-bound and fail closed on incompatible or incomplete reuse. Canonical and snapshot segments receive verified manifests; the deterministic report is published atomically only after replay completes.
- **Smoke evidence:** the retained `build1-final-smoke-20260915` raw journal produced 41 canonical events, 41 snapshots, and 2 health transitions. The final release replay report SHA-256 is `0dd75fb750f765bc7a83b2ddebe539e81ffdb9bb06551e8068cc10d4e1db79d4`; both output journals passed manifest verification.
- **Fault evidence:** every required fault flag was exercised against the retained Tasty capture. Declared applied-fault counters were nonzero, and injected corruption failed without publishing a final report.
- **Quality evidence:** the current 55 Build 2A library tests and 3 session-audit tests pass; strict workspace formatting and Clippy pass. The replay suite includes a regression proving cached regular-session trades cannot contaminate the overnight quote path. Current replay SHA-256 is `55192f0883756ddb1dee7df4f1286f6c49ec565c8a07aac6a1bfb686efb1d723`.
- **Gate status:** **PENDING / NOT ACCEPTED**. After Build 1 passes, the qualification wrapper must replay that complete retained session twice and publish its own atomic verified completion marker. Build 2B implementation exists, but its acceptance remains downstream of this gate.

## Build 2B — Implemented ahead, acceptance dependency pending

- **Authorization boundary:** normalized replay and its UI projection were implemented ahead at the user's direction. Build 2B remains unaccepted until the complete-session Build 1 and Build 2A gates pass.
- **Artifacts:** `tasty6-replay normalized`, `tasty6-replay compare`, `tasty6-replay project-ui`, `scripts/qualify-build2b-replay.sh`, and `docs/build-2b-runbook.md`.
- **No-double-normalization evidence:** the normalized source decodes validated `EventEnvelope` records and enters directly at `SnapshotBuilder`; it has no call path through DXLink or REST normalization.
- **Equivalence contract:** full snapshots retain source lineage and operational health. A separately hashed downstream projection includes every market/reference payload and original timestamp while excluding run-specific IDs, recorder-only health transitions, and delivery time.
- **Real-journal smoke evidence:** using the recorded eight-contract bound, raw and normalized Tasty smoke journals produced 39 identical downstream snapshots with SHA-256 `1f29c82fc60b30013577930d0a4aa164c32582e022bc7e1d6529a7b582e2496a`. The final normalized report SHA-256 is `c05ce9b1ca371122942a9163cbdba6c53d2a84597aa93470e0e8e343c6139f42`.
- **Unattended qualification:** Build 2A now chains Build 2B only after publishing its verified PASS. Build 2B re-verifies both prerequisite checksum bundles, replays normalized data twice, verifies all journals, compares both paths record by record, and publishes an atomic marker only on success.
- **Gate status:** **PENDING / NOT ACCEPTED**. The smoke session proves implementation behavior but is not the retained complete golden session. Build 3 implementation exists ahead of this gate, but Build 3 acceptance remains closed.

## Authoritative Replay UI — Implemented, complete-session acceptance pending

- **Recorded:** 2026-09-16T01:44:46Z
- **Decision:** ADR-0013 is `ACCEPTED`. The application uses React, TypeScript, Vite, SVG, Vitest, and Playwright and is physically disconnected from broker credentials and order capability.
- **Artifacts:** `ui/`, `scripts/start-tasty6-ui.sh`, a locked dependency tree, production bundle, responsive screenshots, the authoritative projection adapter, and the backend replay projection exporter.
- **Implemented behavior:** responsive operating shell, selectable Normal/Extended session, SIM/LIVE execution, and PROD/CERT broker context, authoritative connection state and broker-round-trip latency, pinned mover context, one neutral P10–P90/P25–P75 underlying forecast cone, simultaneous green call and purple put after-cost P&L-return fans on a separate right axis, synchronized pair strikes/breakevens and pair ladder, explicit after-cost probability fields, AUTO/PAUSED/LOCKED pair states, and an authoritative defined-risk Spread Lab showing both legs, payoff zones, calibrated evidence, P&L quantiles, tail risk, and named ranking categories. SVG paths and cones now morph cosmetically over 180–300 ms through `requestAnimationFrame` without React state updates per animation frame; reduced-motion mode applies authoritative geometry immediately. This presentation state remains outside forecasting and trading logic.
- **Replay behavior:** `?replay=/replay-view.json` loads one same-origin, read-only projection containing recorded price history and snapshot lineage. An attached Build 3 journal opens the mover layer; forecast, option, and spread layers remain visibly unavailable until their authoritative inputs exist. The UI never substitutes fixture economics into replay mode.
- **Captured strike visibility:** replay/live-read-only projections expose bounded broker-recorded option references
  separately from modeled contracts. The UI groups outward calls and puts by expiration into synchronized
  reference pairs, shows both selected strike levels simultaneously in their call/put colors, and keeps
  the Pair Intelligence rows at `CHAIN ONLY`. It displays `OPTION P&L FANS UNAVAILABLE` until both sides
  share fresh `SCENARIO_EVALUATED` evidence from one immutable ScenarioSet. Missing mover chains show
  `OPTION STRIKES NOT RECORDED` instead of a silent blank or synthesized strikes. The retained SPY
  session verifies 12 contracts across six strike levels (757–762); the retained ARM replay
  correctly reports that its option chain was not captured.
- **Safety evidence at that checkpoint:** production code contained no fixture adapter or synthetic price animation. It loaded same-origin authoritative projections, polled every two seconds, and failed visibly when unavailable. The newer streamed-UI update above replaces that polling transport. Context selections remain projection-routing requests, not authority: an unconfirmed switch remains visibly pending, `LIVE` selection displays `LIVE REQUESTED · LOCKED`, and broker-write capability remains unchanged. Latency is displayed only when the backend labels a timestamped measurement `BROKER_ROUND_TRIP`.
- **Quality evidence:** typecheck and strict lint pass; 43 unit/component tests pass; production build passes; 21 Chrome browser suites pass across replay, context routing, every published daily-mover detail route, dual-path option, two-leg spread, and open-position maturity projections at desktop, tablet, and mobile viewports. Runtime validation accepts both the replay publisher's `AVAILABLE` option state and the live session engine's more precise `SCENARIO_EVALUATED_UNCALIBRATED` state when complete authoritative contract pairs are present. It rejects malformed projections, incomplete connection/latency evidence, incomplete or cross-ScenarioSet call/put pairs, invalid spread structures/payoff mass, and inconsistent research populations; every viewport proves the current `LIVE LOCKED` control remains disabled after selecting LIVE.
- **Reproducibility evidence:** `package-lock.json` SHA-256 is `e1df98a6761d2524bcdedb70ce9e7e7ae6de753d2d6a1938139208726fc9b54f`.
- **Extended-hours production evidence:** `extended-20260916T032649Z-SPY` confirmed tastytrade `overnight-trading-permitted=true`, used streamer symbol `SPY`, and captured 55 raw records plus 47 real underlying Quote/Trade events in 30 seconds. It reported zero malformed frames, gaps, crossed quotes, stale windows, disconnects, or reconnects. Raw replay, snapshot construction, projection validation, artifact checksums, atomic UI publication, and all six browser suites passed. The UI now displays a smooth $759.485–$759.54 quote path and labels it `Regular closed · Overnight eligible`; forecasts and option candidates remain unavailable.
- **Gate status:** **REPLAY SMOKE PASS / UI-0 PENDING**. Authoritative replay UI acceptance requires Build 2B equivalence on the retained complete session; authoritative mover UI acceptance additionally requires Build 3 ranking equivalence. Predictive and option UI claims remain unavailable.

## Live ARM Safety Contract — Implemented ahead, Build 14 remains closed

- **Decision:** ADR-0014 and ADR-0016 are `ACCEPTED`. Every present or future broker-write capability requires live ARM; the exact, case-sensitive confirmation phrase is `Trade-`. Selecting LIVE is only a context request and cannot arm trading.
- **Core enforcement:** the typed phrase is never retained. A server-side lease is memory-only, defaults to 120 seconds, cannot exceed 300 seconds, is single-use, and is bound to the live session, gate decision, and SHA-256 fingerprint of the exact order intent. Expiry, use, mismatch, or revocation fails closed.
- **UI enforcement:** replay publishes `brokerWriteCapability=NONE`, `gatewayState=UNAVAILABLE`, and `armRequired=true`, so the production button renders disabled as `LIVE LOCKED`. A future healthy isolated gateway must issue the lease; the browser cannot declare itself armed. Exact phrase matching, server rejection, and locked replay behavior are component-tested.
- **Submission boundary:** arming never places an order. The isolated Build 14 gateway implements
  final ticket confirmation, identical-body broker dry-run, a second independent risk check,
  reconciliation, unique submission identifiers, and lease consumption before one broker submission
  attempt. That executable remains disabled and has not submitted an order because upstream
  validation and operational approval do not exist.
- **Quality evidence:** all 64 Rust library tests plus 3 session-audit tests pass; strict workspace Clippy passes; 23 UI unit/component tests and 15 cross-viewport browser suites pass. Release and persistent-session readiness checks pass.
- **Authorization boundary:** the live gateway and broker adapter are implemented but are not
  enabled or connected to the UI. This safety contract does not open Build 14, provide broker-write
  credentials to research/replay/UI processes, or relax any earlier acceptance gate.

## Build 3 — Implemented ahead, acceptance dependencies pending

- **Authorization boundary:** implementation proceeded at the user's direction while the Build 2B stop boundary remains unaccepted. Build 3 cannot pass until Builds 1, 2A, and 2B publish verified completion markers.
- **Artifacts:** `tasty6-movers`, the `tasty6-movers` library boundary, `scripts/qualify-build3-movers.sh`, `docs/build-3-runbook.md`, versioned mover journals/reports, and the mover-aware replay UI projection.
- **Implemented behavior:** configurable 1m/5m/15m/session windows; point-in-time absolute and benchmark-relative return; volume ratio; realized-volatility and IV changes when their baselines exist; spread quality; freshness; stable ranking, rank velocity, and persistence; explicit `MOVER`, `NEAR_MOVER`, `NON_MOVER`, and `INELIGIBLE` statuses with reason codes.
- **Bounded-universe extension:** the read-only recorder now validates the versioned discovery universe against tastytrade active-equity metadata, subscribes at most 100 underlying Quote/Trade/Summary streams, and keeps option Quote/Trade/Greeks/Summary subscriptions confined to the focused ticker. Session returns use the point-in-time previous close; gainers and losers have independent ranks and rank histories. The UI renders separate Top Up and Top Down buckets.
- **Real extended-hours evidence:** `extended-20260916T122011Z-SPY` validated 45 optionable underlyings, captured 286 raw and 615 canonical records in 30 seconds, and emitted 7,452 mover observations. Raw and normalized replay produced the same downstream hash `11c31d93931d0e62b265dabecabd9dbad8b8fffd16b68ed1b344af3dd2cb95c3`. The published pre-market projection contains five fresh advancers and four fresh decliners with unique directional ranks; INTC led up at `+3.81%` and USO led down at `-1.72%`. Acquisition reported zero malformed frames, local gaps, crossed quotes, stale intervals, disconnects, or reconnects; journal and artifact checksums passed.
- **Capacity boundary:** broad discovery is enabled for short scanner sessions. The retained full-session qualification explicitly remains focused on SPY until delta/checkpoint snapshots are implemented and soak-qualified, because the current replay format materializes one complete snapshot per market event. See `docs/mover-discovery.md`.
- **Determinism evidence:** two release runs over the retained Tasty smoke replay each emitted 8 observations with identical ranking SHA-256 `1692159d5a1cba01d88494873f09d6fc5075dee0e6ca5ef3e9981486cfcd4ad8`. The mover journal passed manifest verification. All observations correctly remain ineligible because the short smoke capture lacks a complete configured window.
- **UI behavior:** the replay projection accepts an optional mover journal. It distinguishes an attached stream with no currently eligible movers from a missing Build 3 stream and never substitutes prediction probabilities before Build 4.
- **Quality evidence:** 88 library tests plus 7 executable tests pass; strict formatting and workspace Clippy pass. The mover suite includes a causal test-only 390-minute session-to-date sequence plus daily rollover, persistence/hysteresis, and open-position pinning. Current mover SHA-256 is `522c101c390d5db50124d2375ce30451922ba3a839256bd36bd60d04ca278d50`. UI typecheck, lint, 27 unit/component tests, production build, and 15 cross-viewport browser tests pass.
- **Unattended qualification:** verified Build 2B completion automatically chains Build 3. The harness runs the same mover binary over raw-path and normalized-path golden snapshots, compares lineage-neutral research rankings, verifies both journals/manifests, and only then publishes its atomic completion marker.
- **Gate status:** **PENDING / NOT ACCEPTED**. The complete-session chain must prove raw/normalized mover-ranking equivalence before Build 4 opens.

## Build 4 Prediction Stream — Vertical slice implemented, not accepted

- **Immutable production contract:** `tasty6-predict stream` writes one
  `DECISION_FRAME_DECLARED` and one `PREDICTION_DISPOSITION` for every configured frame × horizon ×
  baseline. `PREDICTION` is a separate immutable event emitted only for `PREDICTED` dispositions.
- **Baselines:** prior, momentum, mean reversion, fixed logistic direction, and fixed return
  regression are recorded. The latter two are deterministic engineering baselines, not trained or
  validated models.
- **Evidence projection:** decision frames and dispositions are projected idempotently into
  `evidence.sqlite`; the event journal remains authoritative. Output refusal prevents accidental
  mutation of a completed run.
- **Complete-stream evidence:** real regular-session capture `live-sim-20260916T134231Z-SPY`
  produced 165 expected and actual observations: 93 predicted, 72 abstained, zero ineligible, zero
  expired, and zero missing. The ledger contains 165 frames and 165 dispositions; the verified
  journal contains 423 events.
- **Determinism:** two independent runs produced identical observation SHA-256
  `186f4bb9a1e5d61ce964095d6991bd9ae84ad1158d12e31f62e7b3686b26338c`. Exact predictor release
  SHA-256 is `6df2127769b5590b9a9bf3bc4617dab116344878c4c793db8fd4643dbdc2aa37`.
- **UI:** the replay projector optionally consumes the immutable Build 4 journal and selects one
  configured model/horizon vintage. The current UI renders the real-session five-minute cone,
  51.73% probability up, 3.46% confidence, ten authoritative movers, and the explicit
  `UNCALIBRATED_BUILD4_BASELINE_V1` label. It does not invent option or position evidence.
- **Safety:** replay remains SIM/read-only, broker write capability is `NONE`, and LIVE remains
  locked. No Build 4 artifact can create a candidate, gate decision, simulated fill, or live order.
- **Quality evidence:** 98 Rust library tests and 9 executable tests pass with strict workspace
  Clippy and formatting. UI typecheck, lint, 27 component tests, production build, and 15 responsive
  browser tests pass.
- **Gate status:** **IMPLEMENTED VERTICAL SLICE / NOT ACCEPTED**. Mover-conditioned feature lineage
  is now present. Accepted Build 3 prerequisites, trained chronological baselines and training
  cutoffs, multi-symbol prediction scheduling, incident recovery qualification, and the retained
  complete-session run remain. Build 5 owns labels, calibration, and forecast validation. See
  `docs/build-4-runbook.md`.

## Pre-Build 4 After-Hours Baseline Experiment — Implemented, not accepted

- **Authorization boundary:** the user requested predictive-model testing on real after-hours data. The diagnostic implementation does not open or pass Build 4, write the production observation ledger, publish forecasts to the UI, or relax Builds 1–3 acceptance dependencies.
- **Artifacts:** the `tasty6-prediction` library, `tasty6-predict evaluate-after-hours`, and `docs/after-hours-prediction-testing.md`. Each experiment atomically stores JSONL prediction records, a machine-readable report, source/config/executable hashes, and verified artifact checksums.
- **Causal contract:** complete SPY × fixed wall-clock frame × 1m/5m horizon observations; fixed prior, 60-second momentum, and 60-second mean-reversion baselines; point-in-time features; future-only delayed labels; separate prediction and outcome dispositions; explicit end-of-capture pending labels; deterministic IDs and results.
- **After-hours protection:** evaluation fails unless the point-in-time recorded broker schedule is
  outside regular open and SPY is overnight-eligible. Premarket, postmarket, and closed phases use
  live quote midpoints and never fall back to a cached regular-session trade. Session phase is
  derived from the recorded schedule so a startup `Pre-market` label cannot survive past `open-at`.
- **Production evidence:** `extended-20260916T043145Z-SPY` retained 950 causal SPY price samples across 896 seconds from 958 underlying market events. Acquisition recorded zero malformed frames, local gaps, crossed quotes, time regressions, stale windows, disconnects, or reconnects. All capture, journal, replay, and artifact checksum gates passed.
- **Raw/normalized equivalence:** raw and normalized replay produced the same downstream hash `223490d7e5f92dc89f3a7f6eef628234fd012cd3cd9faab2b40fd93c831054ad`. Snapshot IDs correctly preserve different replay lineage; after excluding only that lineage field, all 1,074 prediction records were byte-identical with SHA-256 `61d8bd1cf24dad1d35b0cac3f1c02ddf0d2f3778823e88786e87cbc5e7da8410`, and metric projections were identical with SHA-256 `9f70682fbc9a95bce6530c92b5437c7098dc5d79dbd388db0e96459c41f502d8`.
- **Exploratory result on 5-second frames:** at 1m, momentum scored Brier `0.249146` over 155 labeled frames versus the prior's `0.250000`; mean reversion scored `0.254758`. At 5m, mean reversion scored `0.244693` over 107 labeled frames versus the prior's `0.250000`; momentum scored `0.259218`.
- **Dependence sensitivity:** on 60-second frames, the 1m comparison reversed: mean reversion scored Brier `0.228647` over only 13 labels while momentum scored `0.276405`. The 5m comparison had only 9 labels and both models were effectively near the `0.250000` prior. This instability is expected from one short session and prevents an edge claim.
- **Quality evidence:** 68 Rust library tests, 2 prediction-CLI regression tests, and 3 session-audit tests pass; strict workspace formatting and Clippy pass. Tests prove no look-ahead, deterministic repetition, explicit abstention/pending states, correct directional transformations, and rejection of cached regular-session trades in overnight pricing.
- **Gate status:** **EXPLORATORY ONLY / BUILD 4 NOT OPEN**. No tested baseline is validated, promoted, live-eligible, or evidence of after-cost expectancy. Formal Build 4 still requires the immutable production observation ledger, mover/feature lineage, full prediction schema, logistic and return-regression baselines, completeness accounting, recovery behavior, and accepted upstream gates. Build 5 still owns chronological multi-session labels, calibration, and forecast validation.

## Forecast-to-Option Model Diagnostic — Implemented ahead, statistically unvalidated

- **Credential boundary:** Tasty 5 and Tasty 6 were verified to use the same `io.chainhunter.tastytrade` Secret Service profiles. No credential was copied, printed, or persisted. The production tests were read-only.
- **External-feed evidence:** the Tasty 5 exact-option Production probe authenticated, opened DXLink, read a 13,100-contract SPY chain, and returned eight two-sided DXLink quotes, eight REST quote snapshots, eight complete provider-Greek snapshots, and eight TheoPrice events with zero schema mismatches or unexpected symbols. It correctly reported after-hours quote-clock staleness. Tasty 5's DXLink, expression, and local-analytics suites passed.
- **Source-time correction:** Tasty 6 now requests and persists provider event/side timestamps and provider sequences for Quote, Trade, Summary, and Greeks. Historical compact layouts remain replayable. Missing or invalid provider clocks are explicitly labeled receive-timed rather than appearing source-fresh.
- **Expiration correction:** closed-session chain selection requires at least one DTE. The first diagnostic exposed expired zero-DTE contracts; the selector and an independent model guard now reject them. The retained follow-up selected four next-session SPY contracts.
- **Artifacts:** `tasty6-option-model`, `options/src/repricing.rs`, `docs/option-model-testing.md`, strict and research-only reports under `extended-20260916T050551Z-SPY`.
- **Model behavior:** the local, market-anchored model stores Delta, Gamma, Theta, and Vega contributions separately; starts a long option at the ask and liquidation at the bid; applies explicit exit slippage and round-trip fees; and emits `FRESH`, `RESEARCH_ONLY_STALE`, or `UNAVAILABLE` authority.
- **Real linked test:** the causal one-minute momentum forecast used SPY `$758.645`, `P(up)=54.93%`, and expected move `+$0.0750`. Four complete option surfaces were available. Strict mode rejected all four because option quote source clocks were unavailable and Greeks were 117 seconds old versus the 75-second limit. A separately enabled research-only diagnostic modeled all four and favored calls relative to puts under the positive move, but every projection remained non-authoritative.
- **Safety evidence:** standalone stale-research output has no decision authority. The bounded
  full-stream bridge may create explicitly labeled simulation-only candidates from narrowly stale
  inputs, but the candidate layer clears every promotion category; these cannot create gate
  decisions or orders. Expired contracts never project even when stale research is enabled.
- **Reproducibility:** strict report SHA-256 `6494b8b35f3c843c5b15600c38fdbe2244d0c7ca13dd37a7a8ee3f288cd6ddbe`; research-only report SHA-256 `23e114fc9cffa6627ad0dfd828eb56412f71fbd2f066b9cfbbe54869b7809ad0`; linked predictions SHA-256 `cc1ab0709eb39ef4f02e90d3f4ca38389eca59967b98906b4c01fa9db4101770`.
- **Gate status:** **IMPLEMENTED / BEHAVIORALLY VERIFIED / NOT STATISTICALLY VALIDATED**. Regular-session source-timed option outcomes are still required to measure projected-versus-observed option prices, calibration, error distributions, after-cost expectancy, and regime stability. There is no live eligibility.

## Build 6 Defined-Risk Spread Optimizer — Implemented ahead, acceptance blocked by Builds 1–5

- **Authorization boundary:** implementation proceeded at the user's direction. It does not open or pass Build 6; the master dependency gates remain unchanged and Builds 4–5 do not yet provide authoritative forecasts, labels, scenario paths, or calibration evidence.
- **Decision:** ADR-0015 is `ACCEPTED`. A vertical is one atomic two-leg candidate and the optimizer returns immutable outcome distributions rather than recommendations.
- **Artifacts:** `tasty6-options`, `tasty6-candidates`, deterministic candidate/evaluation/ranking JSON, optional strict `spreads[]` UI projection output, and the Defined-Risk Spread Lab.
- **Implemented generation:** bounded bull call debit, bull put credit, bear put debit, and bear call credit structures; same-expiration/right/multiplier checks; fixed-point debit/credit, width, breakeven, maximum after-cost loss/profit, fee, liquidity, and fill-uncertainty arithmetic; explicit rejection reasons; deterministic IDs.
- **Implemented probability evidence:** versioned underlying/volatility/repricer/fill scenario lineage; joint repricing of both legs; conservative stop/invalidation/target/time precedence; target/stop/invalidation/time and max-profit/max-loss probabilities; P05/P25/P50/P75/P95; expected shortfall; expectancy; return on defined risk; full scenario outcomes.
- **Implemented selection:** hard gates precede ranking. Pareto membership and best directional edge, highest EV, best risk efficiency, best downside-adjusted, and best balanced categories remain separate. Every balanced-score component and signed contribution is stored. Reweighting does not mutate evaluation evidence.
- **UI/safety boundary:** the current production replay publishes `spreads=[]` and
  `BLOCKED_UNTRUSTED_OPTION_INPUTS` because the available point-in-time option inputs are explicitly
  research-only stale. The full candidate distributions remain in the ledger but cannot populate
  promotion rankings. The engine and UI have no broker credentials or order capability.
- **Quality evidence:** all 64 Rust library tests plus 3 session-audit tests pass; strict workspace formatting and Clippy pass. The five spread tests cover all four vertical families, exact fixed-point risk arithmetic, path-first outcomes, payoff-zone conservation, invalid lineage/scenario rejection, calibration, hard-gate ranking, transparent score components, and camel-case UI projection. UI typecheck/lint, 23 unit/component tests, production build, and 15 cross-viewport browser tests pass.
- **Gate status:** **IMPLEMENTED AHEAD / NOT ACCEPTED**. Acceptance requires the frozen Build 4 prediction/ledger contract, Build 5 label/calibration evidence, real point-in-time option-chain inputs, versioned upstream scenario producers, ledger persistence, and deterministic golden-session reproduction before Build 7 can receive an accepted upstream candidate for regular-session qualification.
