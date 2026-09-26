# SIM morning runbook

## What starts automatically

At 08:15 America/Chicago on weekdays, `tasty6-market-session.timer` starts one production
read-only tastytrade recorder and the continuous session engine. The session runs for seven hours,
covering the 08:30–15:00 regular equity session with a 15-minute buffer on either side. The UI and
read-only SSE projection server are persistent user services.

The automatic path provides real market acquisition, the daily top-10-up/top-10-down mover roster,
dynamic bounded option subscriptions, unvalidated causal underlying forecasts, and focused UI
projections. It owns no broker-write capability and does not start the live gateway or ARM endpoint.

## Important execution status

`SIM` in the operating-context selector is a safety/venue label. It is not proof that the continuous
simulated order loop is attached. The UI therefore displays one of these independent states:

- `SIM ENGINE ACTIVE`: prediction-driven simulated order, fill, and position management are attached;
- `SIM EVIDENCE REPLAY`: recorded simulation evidence is being reviewed;
- `SIM ENGINE OFFLINE`: market/forecast observation may be active, but no simulated trades can open.

As of the 2026-09-17 closed-loop update, the continuous producer owns a bounded prediction-driven
SIM path: fresh ScenarioSet verticals → hard eligibility rules → atomic simulated exchange →
position manager → position pins → in-progress research. It publishes
`ACTIVE_SIMULATION_EXECUTION` only while those components are attached. This is simulated trading
readiness, not evidence of edge: probabilities remain uncalibrated, research has no promotion
authority, and broker-write capability remains `NONE`.

The SIM selector additionally remains paused during cold replay and whenever normalized source age
exceeds five seconds. This is intentionally stricter than the separate 30-second read-only transport
health threshold: a connected UI is not permission for a lagging engine to create a simulated order.
Position decisions run at one-second resolution and durable maturity evidence is coalesced to
five-second buckets plus every action/status transition.

The initial SIM risk envelope is intentionally narrow: one spread per symbol, maximum five open
positions, maximum $500 defined risk per position, maximum $2,000 aggregate defined risk, and a
fifteen-minute symbol cooldown. The selector also requires positive modeled EV, directional target
edge, EV/risk ≥5%, liquidity ≥40, a fresh quote, fresh option authority, and direction agreement
with TastyCast.

## Before open

Run the infrastructure check:

```bash
./scripts/sim-morning-readiness.sh --infrastructure-only
```

Run the strict trading check:

```bash
./scripts/sim-morning-readiness.sh --strict
```

The strict check must not pass until the projection reports
`availability.simulation=ACTIVE_SIMULATION_EXECUTION`. Infrastructure readiness alone is sufficient
to collect real market evidence and forecasts, but not to claim the app is simulated-trading ready.

Inspect the current operating state with:

```bash
./scripts/market-session-status.sh
```

Open the UI at `http://127.0.0.1:4173`. `Broker write capability: NONE` and an unavailable live
gateway are required throughout this stage.

## Failure behavior

The timer runs an infrastructure preflight before opening the recorder. Missing release binaries,
an unavailable keyring service, clock drift, low disk space, failed UI/projection services, an
unsafe published authority, or a running live gateway blocks startup. The recorder itself performs
the real production authentication and fails closed if the stored credential bundle or broker
session cannot be used.

View failures with:

```bash
journalctl --user-unit tasty6-market-session.service -n 100 --no-pager
```
