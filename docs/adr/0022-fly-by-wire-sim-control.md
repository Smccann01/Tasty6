# ADR 0022: Fly-by-wire supervisory control is bounded and SIM-only

## Status

Accepted for bounded SIM operation.

## Decision

Tasty6 uses a broker-independent supervisory controller to translate authoritative market,
forecast, volatility, execution, and portfolio evidence into reviewed control profiles.

The controller publishes two independent state axes:

- safety: `NOMINAL`, `DEGRADED`, `HALT`, or `RECOVERY`;
- mission: `STANDBY`, `SEARCH`, `TREND_ATTACK`, `RANGE_HARVEST`,
  `LONG_CONVEXITY`, or `MANAGE_ONLY`.

Profiles provide bounded SIM setpoints for strategy families, size, positive-expectancy floors,
fill quality, entry style and TTL, attention capacity, management policy, and hedge mode. Normal
transitions require confirmation and dwell time. Emergency halts are immediate.

## Authority boundary

`ADVISORY` publishes recommendations only. `BOUNDED_SIM` may apply a reviewed profile to the SIM
engine. Neither mode can acquire broker-write capability, weaken compiled portfolio limits, clear
a latched breaker, admit negative expected P&L, or promote research evidence.

Volatility permission is strategy-local. Missing, stale, or unhealthy volatility evidence blocks
variance-specific modes but does not universally block a separately qualified directional trade.

Operator intent and controller authority changes use the existing run-scoped, fresh, reasoned,
append-only command path. Control transitions are recorded in `fly-by-wire-control.t6j`.

## Recovery and rollback

Source staleness, engine stoppage, performance overload, operator pause, audit backpressure, or
the compiled session-loss limit immediately select `HALT_V1`. Recovery requires stable confirmed
frames. Restart begins in recovery probation and grants no entry authority until the supervisor
confirms a qualified mode.

## UI contract

The cockpit displays actual and commanded modes, profile identity and hash, applied setpoints,
interlocks, transition progress, next condition, and recent transitions. Low-level overlays remain
available as advanced audited controls, but they cannot override the fly-by-wire safety envelope.
