# Option Prediction and Modeling Test

## Scope

This test links a causal underlying forecast to point-in-time option quotes and provider Greeks. It verifies ingestion, lineage, freshness enforcement, and conditional option-value modeling. It does not claim that one overnight observation validates predictive accuracy or trading expectancy.

The model is read-only and has no credential, candidate-promotion, simulation-order, or broker-order capability.

## Credential source

Tasty 5 and Tasty 6 use the same GNOME Secret Service identity:

```text
service  io.chainhunter.tastytrade
profile  prod | cert
```

Credentials and access tokens remain memory-only. Secret values are never copied into the Tasty 6 repository, command line, report, or log.

## Production connectivity evidence

The Tasty 5 read-only exact-option probe was run against Production for SPY. It authenticated successfully and observed:

```text
chain contracts             13,100
selected contracts               8
two-sided DXLink quotes           8
REST option quote snapshots       8
provider Greek snapshots          8
Greeks with calculation price     8
Greeks with Rho                    8
TheoPrice snapshots               8
schema mismatches                  0
unexpected symbols                0
```

The probe correctly classified the after-hours quote clock as stale/unavailable for decision authority. The Tasty 5 expression, local-analytics, and DXLink suites also passed.

## Tasty 6 implementation

Tasty 6 now requests and persists provider source clocks and sequences for Quote, Trade, Summary, and Greeks while retaining compatibility with historical compact feed layouts.

The conditional option model is:

```text
option value change =
    Delta × underlying move
  + 0.5 × Gamma × underlying move²
  + Theta × elapsed-day fraction
  + Vega × IV-point change
```

It is anchored to executable market prices:

```text
long entry       = ask
initial exit     = bid
projected exit   = bid + modeled change - exit slippage
projected P&L    = (projected exit - ask) × multiplier - round-trip fees
```

Every component is stored separately. This local approximation is appropriate for short-horizon sensitivity analysis; it is not an expiration payoff model or a substitute for later American-option repricing validation.

## Authority states

```text
FRESH
RESEARCH_ONLY_STALE
UNAVAILABLE
```

Strict mode requires source-timed quotes and Greeks within configured age limits. Missing quote
clocks, stale Greeks, invalid economics, and expired contracts fail closed. `--allow-stale-research`
permits an explicitly labeled diagnostic projection. The bounded full-stream bridge may create
simulation-only candidate experiments from narrowly stale inputs, but the candidate layer clears
all promotion/ranking categories; no such evidence can enter a gate or order path.

## Real linked test

The retained session is:

```text
data/extended-hours/extended-20260916T050551Z-SPY
```

It captured four complete, non-expired near-money SPY option surfaces. The causal 60-second momentum forecast was:

```text
SPY source price          $758.645
P(up)                      54.93%
expected return             0.009887%
expected underlying move   +$0.0750
```

Strict option modeling produced:

```text
status                 BLOCKED_UNTRUSTED_OPTION_INPUTS
fresh projections      0
unavailable             4
reason                  quote source clock unavailable + Greeks older than 75s
```

The separately enabled research-only diagnostic projected smaller losses for both calls than both puts under the positive underlying move, while including bid/ask friction, slippage, theta, and fees. Every result remained labeled `RESEARCH_ONLY_STALE`.

## Commands

```bash
target/release/tasty6-predict evaluate-after-hours \
  data/extended-hours/extended-20260916T050551Z-SPY/replay \
  --output-dir data/extended-hours/extended-20260916T050551Z-SPY/prediction-baselines \
  --symbol SPY \
  --horizons-seconds 60

target/release/tasty6-option-model \
  data/extended-hours/extended-20260916T050551Z-SPY/replay/canonical.t6j \
  --prediction-records data/extended-hours/extended-20260916T050551Z-SPY/prediction-baselines/predictions.jsonl \
  --output data/extended-hours/extended-20260916T050551Z-SPY/option-model-strict.json \
  --model momentum \
  --horizon-seconds 60
```

## What remains to validate

Predictive option accuracy requires regular-session observations with source-timed quotes at both the decision time and future horizon. The scheduled complete-session recorder now contains the source-time schema and non-expired after-hours chain selection. Its results can measure projected-versus-observed option value, P&L error, direction accuracy, and performance after costs. Until that chronological evidence exists, the option model is implemented and behaviorally verified but not statistically validated or live-eligible.
