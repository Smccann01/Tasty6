import { render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { App } from '../src/app/App'
import { parseAuthoritativeView } from '../src/adapters/authoritativeAdapter'
import type { ResearchTradeView, StrategyOpportunityView, StrikeModelEvidenceView } from '../src/domain/view'
import { authoritativeConnectedSimTestView, authoritativeHybridPositionTestView, authoritativePositionTestView, authoritativeSpreadTestView, authoritativeTestView, controlPlaneTestView, marketOnlyTestView } from './support/authoritativeView'

function researchTrade(id: string, tradingDate: string, symbol: string, pnlMicros: number): ResearchTradeView {
  return {
    trade_id: id,
    trading_date: tradingDate,
    symbol,
    structure: 'BULL_CALL_DEBIT',
    status: 'CLOSED',
    result: pnlMicros > 0 ? 'WIN' : 'LOSS',
    quantity: 1,
    opened_at: `${tradingDate}T14:30:00Z`,
    closed_at: `${tradingDate}T14:42:00Z`,
    duration_seconds: 720,
    entry_cash_flow_micros: -200_000_000,
    exit_cash_flow_micros: 200_000_000 + pnlMicros,
    pnl_micros: pnlMicros,
    maximum_loss_micros: 200_000_000,
    return_on_defined_risk: pnlMicros / 200_000_000,
    exit_trigger: pnlMicros > 0 ? 'PROFIT_TARGET' : 'STOP_LOSS',
    fees_micros: 2_000_000,
    prediction_id: `prediction-${id}`,
    candidate_id: `candidate-${id}`,
    policy_version: 'target30_stop20_time15_live_sim_v1',
    legs: [
      { contract_id: `${id}-long`, action: 'BUY', side: 'CALL', strike_micros: 100_000_000, quantity: 1 },
      { contract_id: `${id}-short`, action: 'SELL', side: 'CALL', strike_micros: 105_000_000, quantity: 1 },
    ],
  }
}

function strikeModelEvidence(): StrikeModelEvidenceView {
  const comparison = {
    segment: 'ALL', samples: 240, evidenceDays: 10, analyticalBrier: 0.18,
    evidenceStatus: 'REVIEWABLE' as const,
    challengerBrier: 0.15, brierSkillScore: 1 - 0.15 / 0.18, brierDelta: -0.03,
    brierDeltaCi95Lower: -0.05, brierDeltaCi95Upper: -0.01,
    analyticalTouchTimeMaeSeconds: 112, challengerTouchTimeMaeSeconds: 91,
  }
  return {
    schemaVersion: 1, status: 'V3_1_SHADOW_EVIDENCE', authority: 'NO_PROMOTION_AUTHORITY',
    generatedAt: '2026-09-18T22:00:00Z', throughTradingDate: '2026-09-18', evidenceDays: 10,
    minimumReviewDays: 10, challengerSamples: 240,
    comparison: { overall: comparison, byDistance: [{ ...comparison, segment: '1.0σ' }], byHorizon: [], bySide: [], byRegime: [{ ...comparison, segment: 'TREND_UP' }], bySymbol: [], bySessionPhase: [] },
    gridMacroBrier: { analytical: 0.18, challenger: 0.15 },
    timeIntegratedBrier: { analytical: 0.19, challenger: 0.16 },
    qualification: { eligibleForCalibrationReview: true, requiredBrierSkillScore: 0.03, dayBlockBootstrapReplicates: 2000, confidenceRule: 'UPPER_95_PERCENT_DELTA_BELOW_ZERO', touchTimeMaeTolerance: 0.05, note: 'Evidence only.' },
    pruning: { compatibilitySamples: 500, rejectedCandidates: 200, maturedRejectedCandidates: 180, falseTouchPrunes: 2, falseTouchPruneRate: 2 / 180, rejectedPositiveModeledEv: 1, rejectedPositiveModeledEvRate: 0.005, realizedCounterfactualTrades: 40, realizedProfitableCounterfactuals: 3, realizedFalseEconomicPruneRate: 0.075, realizedCounterfactualPnlMicros: -12_000_000, counterfactualAuthority: 'BOUNDED_STABLE_ID_SAMPLE_RESEARCH_ONLY', estimatedScenarioEvaluationsSaved: 200, estimatedComputeSavedMicros: 450_000, estimateAuthority: 'COUNTERFACTUAL_FROM_OBSERVED_PER_CANDIDATE_COST' },
    hierarchyScoreBuckets: [{ minimumScore: 0.7, maximumScore: 0.8, samples: 12, wins: 8, winRate: 8 / 12, expectancyMicros: 12_500_000, totalPnlMicros: 150_000_000, authority: 'SHADOW_ONLY_NO_EXECUTION_AUTHORITY', population: 'CONDITIONAL_ON_SIM_SELECTION' }],
  }
}

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
  window.history.replaceState({}, '', '/')
})

describe('authoritative market application', () => {
  it('loads recorded market data by default without a fixture fallback', async () => {
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => marketOnlyTestView(),
    } as Response)

    render(<App />)

    expect(await screen.findByText('REPLAY · RECORDED MARKET DATA')).toBeInTheDocument()
    expect(screen.getByText('SIM ENGINE OFFLINE')).toBeInTheDocument()
    expect(screen.getByText('PREDICTION UNAVAILABLE')).toBeInTheDocument()
    expect(screen.getByText('No option chain recorded for this symbol')).toBeInTheDocument()
    expect(screen.getByText('Defined-risk optimizer unavailable')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('tab', { name: /Positions/ }))
    expect(screen.getByRole('heading', { name: 'Open Positions' })).toBeInTheDocument()
    expect(screen.getByText('No open simulated positions')).toBeInTheDocument()
    expect(screen.getByText('Broker write capability: NONE')).toBeInTheDocument()
    expect(fetchSpy).toHaveBeenCalledOnce()
    expect(String(fetchSpy.mock.calls[0][0])).toContain('/projection-api/view')
    expect(document.body).not.toHaveTextContent('FIXTURE')
    expect(document.body).not.toHaveTextContent('synthetic')
  })

  it('opens the cockpit workspace from the header without inventing control-plane numbers', async () => {
    const view = marketOnlyTestView()
    view.controlPlane = controlPlaneTestView()
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => view,
    } as Response)
    render(<App />)
    expect(await screen.findByRole('button', { name: 'Cockpit' })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Cockpit' }))
    expect(screen.getByRole('heading', { name: 'Cockpit' })).toBeInTheDocument()
    expect(screen.getAllByText('TASTY6_FORECAST_TRADE_POLICY_V2_DIRECTIONAL_BREAKOUT').length).toBeGreaterThan(0)
    expect(screen.queryByText('Defined-risk optimizer unavailable')).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Back to market' }))
    expect(screen.getByText('Defined-risk optimizer unavailable')).toBeInTheDocument()
  })

  it('keeps the primary symbol pinned until the operator explicitly opens a mover', async () => {
    const reference = marketOnlyTestView()
    reference.symbol = 'SPY'
    reference.movers = [{
      symbol: 'AMD', direction: 'UP', rank: 1, previousRank: 2, price: 185,
      changePercent: 3.2, modelUpProbability: 0.71, freshnessMs: 20,
      sparkline: [8, 10], status: 'MOVER', windowSeconds: 23_400,
    }]
    const actionable = structuredClone(authoritativeTestView)
    actionable.symbol = 'AMD'
    actionable.movers = structuredClone(reference.movers)
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => ({
      ok: true,
      json: async () => String(input).includes('symbol=AMD') ? actionable : reference,
    } as Response))
    const user = userEvent.setup()

    render(<App />)

    expect(await screen.findByRole('heading', { name: 'SPY' })).toBeInTheDocument()
    expect(fetchSpy).toHaveBeenCalledOnce()
    await user.click(screen.getByRole('button', { name: /AMD/ }))
    await waitFor(() => expect(String(fetchSpy.mock.calls.at(-1)?.[0])).toContain('symbol=AMD'))
    expect(await screen.findByRole('heading', { name: 'AMD' })).toBeInTheDocument()
    expect(screen.getByText('CALL P&L')).toBeInTheDocument()
    expect(screen.getByText('PUT P&L')).toBeInTheDocument()
  })

  it('returns to the authoritative base view when a rotated symbol projection is unavailable', async () => {
    const reference = marketOnlyTestView()
    reference.symbol = 'SPY'
    reference.movers = [{
      symbol: 'AMD', direction: 'UP', rank: 1, previousRank: 2, price: 185,
      changePercent: 3.2, modelUpProbability: 0.71, freshnessMs: 20,
      sparkline: [8, 10], status: 'MOVER', windowSeconds: 23_400,
    }]
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
      const url = String(input)
      if (url.includes('symbol=AMD') || url.includes('/views/AMD.json')) {
        return { ok: false, status: 404 } as Response
      }
      return { ok: true, json: async () => structuredClone(reference) } as Response
    })
    const user = userEvent.setup()

    render(<App />)

    expect(await screen.findByRole('heading', { name: 'SPY' })).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: /AMD/ }))
    await waitFor(() => expect(fetchSpy.mock.calls.some(([input]) => String(input).includes('symbol=AMD'))).toBe(true))
    expect(await screen.findByRole('heading', { name: 'SPY' })).toBeInTheDocument()
    expect(await screen.findByText('No published forecast for AMD in this session')).toBeInTheDocument()
    expect(screen.queryByText('Market data unavailable')).not.toBeInTheDocument()
  })

  it('keeps a searched universe ticker pinned when it is not a mover', async () => {
    const reference = marketOnlyTestView()
    reference.symbol = 'SPY'
    reference.discoveryUniverse = ['SPY', 'QQQ', 'PLTR']
    const forecast = structuredClone(authoritativeTestView)
    forecast.symbol = 'QQQ'
    forecast.discoveryUniverse = ['SPY', 'QQQ', 'PLTR']
    forecast.movers = []
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => ({
      ok: true,
      json: async () => String(input).includes('symbol=QQQ') ? structuredClone(forecast) : structuredClone(reference),
    } as Response))
    const user = userEvent.setup()

    render(<App />)

    expect(await screen.findByRole('heading', { name: 'SPY' })).toBeInTheDocument()
    await user.type(screen.getByRole('textbox', { name: 'Ticker' }), 'QQQ')
    await user.click(screen.getByRole('button', { name: 'Forecast' }))
    await waitFor(() => expect(String(fetchSpy.mock.calls.at(-1)?.[0])).toContain('symbol=QQQ'))
    expect(await screen.findByRole('heading', { level: 1, name: 'QQQ' })).toBeInTheDocument()
    expect(screen.getByRole('dialog', { name: 'QQQ' })).toBeInTheDocument()
    expect(screen.queryByText('Market data unavailable')).not.toBeInTheDocument()
    await waitFor(() => {
      const last = String(fetchSpy.mock.calls.at(-1)?.[0] ?? '')
      expect(last.includes('symbol=QQQ') || last.includes('/views/QQQ.json')).toBe(true)
    })
  })

  it('opens a recorded forecast when the live session has not published the ticker', async () => {
    const streams: Array<{ url: string; closed: boolean }> = []
    class EventSourceStub {
      readonly url: string
      closed = false

      constructor(url: string | URL) {
        this.url = String(url)
        streams.push(this)
      }

      addEventListener() {}
      removeEventListener() {}

      close() {
        this.closed = true
      }
    }
    vi.stubGlobal('EventSource', EventSourceStub)
    const reference = marketOnlyTestView()
    reference.symbol = 'SPY'
    reference.discoveryUniverse = ['SPY', 'AMD']
    const recorded = structuredClone(authoritativeTestView)
    recorded.symbol = 'AMD'
    recorded.discoveryUniverse = ['SPY', 'AMD']
    vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => {
      const url = String(input)
      if (url.includes('/views/AMD.json')) {
        return { ok: true, json: async () => structuredClone(recorded) } as Response
      }
      if (url.includes('symbol=AMD')) {
        return { ok: false, status: 404 } as Response
      }
      return { ok: true, json: async () => structuredClone(reference) } as Response
    })
    const user = userEvent.setup()

    render(<App />)

    expect(await screen.findByRole('heading', { name: 'SPY' })).toBeInTheDocument()
    await user.type(screen.getByRole('textbox', { name: 'Ticker' }), 'AMD')
    await user.click(screen.getByRole('button', { name: 'Forecast' }))
    expect(await screen.findByRole('heading', { level: 1, name: 'AMD' })).toBeInTheDocument()
    expect(screen.getByRole('dialog', { name: 'AMD' })).toBeInTheDocument()
    expect(screen.getByText(/Recorded forecast for AMD/)).toBeInTheDocument()
    expect(screen.queryByText('Market data unavailable')).not.toBeInTheDocument()
    const liveAmdStream = streams.find(({ url }) => url.includes('symbol=AMD'))
    expect(liveAmdStream?.closed).toBe(true)
  })

  it('does not confuse the SIM context selector with an active simulated execution loop', async () => {
    const view = authoritativeConnectedSimTestView()
    view.availability.simulation = 'OBSERVATION_ONLY_NO_ORDER_LOOP'
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({ ok: true, json: async () => view } as Response)

    render(<App />)

    expect(await screen.findByText('SIM ENGINE OFFLINE')).toBeInTheDocument()
    expect(screen.getByText(/no simulated order loop/i)).toBeInTheDocument()
  })

  it('labels the attached continuous selector, exchange, and manager as active SIM', async () => {
    const view = authoritativeConnectedSimTestView()
    view.availability.simulation = 'ACTIVE_SIMULATION_EXECUTION'
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({ ok: true, json: async () => view } as Response)

    render(<App />)

    expect(await screen.findByText('SIM ENGINE ACTIVE')).toBeInTheDocument()
    expect(screen.getByText(/simulated order, fill, and position manager connected/i)).toBeInTheDocument()
  })

  it('keeps SIM and LIVE position populations separate and labels unreconciled live state', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => marketOnlyTestView(),
    } as Response)
    const user = userEvent.setup()
    render(<App />)

    await screen.findByText('No open simulated positions')
    await user.click(screen.getByRole('tab', { name: /Positions/ }))
    await user.click(screen.getByRole('button', { name: /LIVE 0/ }))
    expect(screen.getByText('No reconciled live positions')).toBeInTheDocument()
    expect(screen.getAllByText('LIVE LOCKED').length).toBeGreaterThan(0)
    expect(screen.getByText(/independent broker reconciliation/i)).toBeInTheDocument()
  })

  it('renders only authoritative open-position lifecycle fields', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => authoritativePositionTestView(),
    } as Response)
    render(<App />)

    expect((await screen.findAllByText('185/190 CALL DEBIT SPREAD')).length).toBeGreaterThanOrEqual(2)
    expect(screen.getAllByText('+$31.00').length).toBeGreaterThanOrEqual(2)
    expect(screen.getByText('OPEN')).toBeInTheDocument()
    expect(screen.getAllByText('HOLD').length).toBeGreaterThanOrEqual(2)
    expect(screen.getByText(/12.5% RoR/)).toBeInTheDocument()
    expect(screen.getByRole('region', { name: 'Selected open trade maturity' })).toBeInTheDocument()
    expect(screen.getAllByText('Directional edge').length).toBeGreaterThanOrEqual(1)
    expect(screen.getAllByText('53.8%').length).toBeGreaterThanOrEqual(1)
    expect(screen.getByText(/Updated/)).toBeInTheDocument()
    expect(screen.queryByText('No open simulated positions')).not.toBeInTheDocument()
  })

  it('shows the portfolio-wide position book and navigates a selected trade to its chart symbol', async () => {
    const initial = authoritativePositionTestView()
    initial.positions[0].symbol = 'AMD'
    const amd = authoritativePositionTestView()
    amd.symbol = 'AMD'
    amd.positions[0].symbol = 'AMD'
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => ({
      ok: true,
      json: async () => String(input).includes('symbol=AMD') ? amd : initial,
    } as Response))
    const user = userEvent.setup()

    render(<App />)

    await user.click(await screen.findByRole('tab', { name: /Positions/ }))
    const row = await screen.findByRole('row', { name: /AMD.*CALL DEBIT SPREAD/i })
    await user.click(row)
    await waitFor(() => expect(String(fetchSpy.mock.calls.at(-1)?.[0])).toContain('symbol=AMD'))
    expect(await screen.findByRole('heading', { name: 'AMD' })).toBeInTheDocument()
    expect(screen.getByRole('region', { name: 'Selected open trade maturity' })).toBeInTheDocument()
  })

  it('opens position maturity directly from the pinned ticker rail', async () => {
    const initial = authoritativePositionTestView()
    initial.positions[0].symbol = 'AMD'
    initial.movers = [{
      symbol: 'AMD', direction: 'UP', rank: 1, previousRank: 2, price: 185,
      changePercent: 3.2, modelUpProbability: 0.71, freshnessMs: 20,
      sparkline: [8, 10], status: 'MOVER', windowSeconds: 23_400,
    }]
    const amd = structuredClone(initial)
    amd.symbol = 'AMD'
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockImplementation(async (input) => ({
      ok: true,
      json: async () => String(input).includes('symbol=AMD') ? amd : initial,
    } as Response))
    const user = userEvent.setup()

    render(<App />)

    await user.click(await screen.findByRole('button', { name: 'Track open AMD position' }))
    await waitFor(() => expect(String(fetchSpy.mock.calls.at(-1)?.[0])).toContain('symbol=AMD'))
    expect(await screen.findByRole('heading', { name: 'AMD' })).toBeInTheDocument()
    expect(screen.getByRole('region', { name: 'Selected open trade maturity' })).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'AMD · Open Trade Maturity' })).toBeInTheDocument()
  })

  it('shows reconciled external live positions as visible but management-blocked', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => authoritativeHybridPositionTestView(),
    } as Response)
    const user = userEvent.setup()
    render(<App />)

    expect(await screen.findByText('HYBRID · LIVE TASTYTRADE MARKET (READ ONLY)')).toBeInTheDocument()
    await user.click(screen.getByRole('tab', { name: /Positions/ }))
    await user.click(screen.getByRole('button', { name: /LIVE 1/ }))
    expect(screen.getAllByText('BROKER Equity Option · POLICY UNASSIGNED').length).toBeGreaterThanOrEqual(1)
    expect(screen.getAllByText('MANAGEMENT BLOCKED').length).toBeGreaterThanOrEqual(1)
    expect(screen.getByText(/OPEN.UNMANAGED/)).toBeInTheDocument()
    expect(screen.getByText('-1.5')).toBeInTheDocument()
  })

  it('rejects position probability evidence without an explicit authority level', async () => {
    const view = authoritativePositionTestView()
    view.positions[0].probabilityAuthorityLevel = null
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => view,
    } as Response)

    render(<App />)

    expect(await screen.findByText('Market data unavailable')).toBeInTheDocument()
    expect(screen.getByText(/failed its runtime contract/i)).toBeInTheDocument()
  })

  it('renders immutable research populations without claiming promotion authority', async () => {
    const view = marketOnlyTestView()
    view.research = {
      schema_version: 1,
      status: 'BUILD_10_RESEARCH_COMPLETE',
      experiment_name: 'recorded-session-test',
      source_sha256: 'b'.repeat(64),
      code_version: 'test-code-v1',
      config_hash: 'a'.repeat(64),
      cost_model_version: 'cost-v1',
      fill_policy_version: 'fill-v1',
      observations: 12,
      metrics: [{
        population: 'SIMULATION_SELECTED',
        observations: 12,
        completed_trades: 10,
        wins: 4,
        losses: 6,
        win_rate: 0.4,
        average_win_micros: 20_000_000,
        average_loss_micros: -30_000_000,
        expectancy_micros: -10_000_000,
        total_pnl_micros: -100_000_000,
        maximum_drawdown_micros: 120_000_000,
        total_slippage_micros: 10_000_000,
        total_fees_micros: 5_000_000,
      }],
    }
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => view,
    } as Response)

    render(<App />)

    expect(await screen.findByText('recorded-session-test · 12 observations')).toBeInTheDocument()
    expect(screen.getByText('NEGATIVE AFTER-COST EXPECTANCY')).toBeInTheDocument()
    expect(screen.getByText('NO PROMOTION AUTHORITY')).toBeInTheDocument()
    expect(screen.getAllByText('−$10.00')).toHaveLength(2)
  })

  it('shows authoritative daily results and every filled trade with expandable lineage', async () => {
    const view = marketOnlyTestView()
    const win = researchTrade('sim-win', '2026-09-16', 'AMD', 40_000_000)
    const loss = researchTrade('sim-loss', '2026-09-15', 'NVDA', -25_000_000)
    view.research = {
      schema_version: 1,
      status: 'LIVE_SESSION_RESEARCH_UNVALIDATED',
      experiment_name: 'daily-ledger-test',
      source_sha256: 'b'.repeat(64),
      code_version: 'test-code-v1',
      config_hash: 'a'.repeat(64),
      cost_model_version: 'cost-v1',
      fill_policy_version: 'fill-v1',
      observations: 2,
      filled_trades: 2,
      daily_summaries: [
        { trading_date: '2026-09-16', filled_trades: 1, completed_trades: 1, open_trades: 0, wins: 1, losses: 0, win_rate: 1, realized_pnl_micros: 40_000_000, expectancy_micros: 40_000_000, maximum_drawdown_micros: 0, total_fees_micros: 2_000_000 },
        { trading_date: '2026-09-15', filled_trades: 1, completed_trades: 1, open_trades: 0, wins: 0, losses: 1, win_rate: 0, realized_pnl_micros: -25_000_000, expectancy_micros: -25_000_000, maximum_drawdown_micros: 25_000_000, total_fees_micros: 2_000_000 },
      ],
      trades: [win, loss],
      strike_model_evidence: strikeModelEvidence(),
      metrics: [{
        population: 'SIMULATION_SELECTED', observations: 2, completed_trades: 2,
        wins: 1, losses: 1, win_rate: 0.5, average_win_micros: 40_000_000,
        average_loss_micros: -25_000_000, expectancy_micros: 7_500_000,
        total_pnl_micros: 15_000_000, maximum_drawdown_micros: 25_000_000,
        total_slippage_micros: 0, total_fees_micros: 4_000_000,
      }],
    }
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({ ok: true, json: async () => view } as Response)
    const user = userEvent.setup()

    render(<App />)

    await user.click(await screen.findByRole('button', { name: /Daily P&L/ }))
    const dailyDialog = screen.getByRole('dialog', { name: 'Daily P&L' })
    expect(dailyDialog).toHaveTextContent('AMD')
    expect(dailyDialog).toHaveTextContent('+$40.00')
    expect(dailyDialog).toHaveTextContent('prediction prediction-sim-win')
    expect(dailyDialog).toHaveTextContent('candidate candidate-sim-win')
    await user.selectOptions(screen.getByLabelText('Daily P&L trading date'), '2026-09-15')
    expect(dailyDialog).toHaveTextContent('NVDA')
    expect(dailyDialog).toHaveTextContent('−$25.00')
    await user.click(screen.getByRole('button', { name: 'Close daily P&L' }))
    expect(screen.queryByRole('dialog', { name: 'Daily P&L' })).not.toBeInTheDocument()

    await user.click(await screen.findByRole('tab', { name: /Research/ }))
    expect(screen.getByRole('heading', { name: 'Trades by date' })).toBeInTheDocument()
    expect(screen.getByText(/Sep 16, 2026/)).toBeInTheDocument()
    expect(screen.getByText(/Sep 15, 2026/)).toBeInTheDocument()
    expect(screen.getByText('AMD')).toBeInTheDocument()
    expect(screen.getByText('NVDA')).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'Strike model · analytical control vs learned hazard' })).toBeInTheDocument()
    expect(screen.getByText('CALIBRATION REVIEW ELIGIBLE')).toBeInTheDocument()
    expect(screen.getAllByText('16.7%').length).toBeGreaterThanOrEqual(1)
    expect(screen.getByText('1.1%')).toBeInTheDocument()
    expect(screen.getByText('100.0%')).toBeInTheDocument()
    expect(screen.getByText('0.0%')).toBeInTheDocument()
    expect(screen.getAllByText('+$40.00').length).toBeGreaterThanOrEqual(1)
    await user.click(screen.getAllByText('Details')[0])
    expect(screen.getByText('prediction prediction-sim-win')).toBeInTheDocument()
    expect(screen.getByText('candidate candidate-sim-win')).toBeInTheDocument()
  })

  it('accepts range research trades with their authoritative leg counts', () => {
    const view = marketOnlyTestView()
    const callFly = researchTrade('call-fly', '2026-09-29', 'SPY', -10_000_000)
    callFly.structure = 'CALL_BUTTERFLY'
    callFly.legs.push({
      contract_id: 'call-fly-upper',
      action: 'BUY',
      side: 'CALL',
      strike_micros: 110_000_000,
      quantity: 1,
    })
    const ironFly = researchTrade('iron-fly', '2026-09-29', 'SPY', -20_000_000)
    ironFly.structure = 'IRON_BUTTERFLY'
    ironFly.legs.push(
      { contract_id: 'iron-fly-short-call', action: 'SELL', side: 'CALL', strike_micros: 105_000_000, quantity: 1 },
      { contract_id: 'iron-fly-long-call', action: 'BUY', side: 'CALL', strike_micros: 110_000_000, quantity: 1 },
    )
    view.research = {
      schema_version: 1,
      status: 'LIVE_SESSION_RESEARCH_UNVALIDATED',
      experiment_name: 'range-ledger-test',
      source_sha256: 'b'.repeat(64),
      code_version: 'test-code-v1',
      config_hash: 'a'.repeat(64),
      cost_model_version: 'cost-v1',
      fill_policy_version: 'fill-v1',
      observations: 2,
      filled_trades: 2,
      daily_summaries: [{
        trading_date: '2026-09-29', filled_trades: 2, completed_trades: 2, open_trades: 0,
        wins: 0, losses: 2, win_rate: 0, realized_pnl_micros: -30_000_000,
        expectancy_micros: -15_000_000, maximum_drawdown_micros: 30_000_000,
        total_fees_micros: 4_000_000,
      }],
      trades: [callFly, ironFly],
      metrics: [{
        population: 'SIMULATION_SELECTED', observations: 2, completed_trades: 2,
        wins: 0, losses: 2, win_rate: 0, average_win_micros: null,
        average_loss_micros: -15_000_000, expectancy_micros: -15_000_000,
        total_pnl_micros: -30_000_000, maximum_drawdown_micros: 30_000_000,
        total_slippage_micros: 0, total_fees_micros: 4_000_000,
      }],
    }

    expect(parseAuthoritativeView(view).research?.trades).toHaveLength(2)

    const malformed = structuredClone(view)
    malformed.research?.trades?.[1]?.legs.pop()
    expect(() => parseAuthoritativeView(malformed)).toThrow(/runtime contract \(research\)/)

    const positionView = authoritativePositionTestView()
    const position = positionView.positions[0]
    position.structure = 'CALLBUTTERFLY'
    position.legs?.push({
      contractId: 'position-upper-call',
      action: 'BUY',
      side: 'CALL',
      strike: 110,
      quantity: 1,
    })
    expect(parseAuthoritativeView(positionView).positions[0]?.legs).toHaveLength(3)

    const malformedPosition = structuredClone(positionView)
    malformedPosition.positions[0]?.legs?.pop()
    expect(() => parseAuthoritativeView(malformedPosition)).toThrow(/runtime contract \(positions\)/)
  })

  it('rejects internally inconsistent research evidence', async () => {
    const view = marketOnlyTestView()
    view.research = {
      schema_version: 1,
      status: 'BUILD_10_RESEARCH_COMPLETE',
      experiment_name: 'invalid-test',
      source_sha256: 'b'.repeat(64),
      code_version: 'test-code-v1',
      config_hash: 'a'.repeat(64),
      cost_model_version: 'cost-v1',
      fill_policy_version: 'fill-v1',
      observations: 2,
      metrics: [{
        population: 'SIMULATION_SELECTED', observations: 1, completed_trades: 0,
        wins: 0, losses: 0, win_rate: null, average_win_micros: null,
        average_loss_micros: null, expectancy_micros: null, total_pnl_micros: 0,
        maximum_drawdown_micros: 0, total_slippage_micros: 0, total_fees_micros: 0,
      }],
    }
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => view,
    } as Response)

    render(<App />)

    expect(await screen.findByText('Market data unavailable')).toBeInTheDocument()
    expect(screen.getByText(/failed its runtime contract/i)).toBeInTheDocument()
  })

  it('surfaces an authoritative manager exit requirement and reason', async () => {
    const view = authoritativePositionTestView()
    view.positions[0].managerAction = 'EXIT_REQUIRED'
    view.positions[0].exitTrigger = 'STOP_LOSS'
    view.positions[0].executionInstruction = 'AUTO_EXIT_SIMULATION'
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => view,
    } as Response)
    render(<App />)

    expect((await screen.findAllByText('EXIT REQUIRED')).length).toBeGreaterThanOrEqual(2)
    expect(screen.getByText('STOP LOSS')).toBeInTheDocument()
  })

  it('uses authoritative contract data without animating a fabricated price', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => structuredClone(authoritativeTestView),
    } as Response)
    const user = userEvent.setup()
    render(<App />)

    await screen.findByText('REPLAY · RECORDED MARKET DATA')
    await user.click(screen.getByRole('tab', { name: /Pairs/ }))
    await user.click(screen.getByRole('button', { name: 'Select pair 190.0 call and 180.0 put' }))
    expect((screen.getByLabelText('Strike pair') as HTMLSelectElement).value).toContain('190')
    await user.click(screen.getByRole('button', { name: 'Cycle pairs' }))
    expect(screen.getByRole('button', { name: 'Stop cycling' })).toBeInTheDocument()
    expect(screen.getByText('CALL P&L')).toBeInTheDocument()
    expect(screen.getByText('PUT P&L')).toBeInTheDocument()
    expect(screen.getAllByText('$185.00').length).toBeGreaterThanOrEqual(1)
  })

  it('routes requested hours, execution mode, and broker environment without unlocking LIVE', async () => {
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => structuredClone(authoritativeTestView),
    } as Response)
    const user = userEvent.setup()
    render(<App />)

    await screen.findByText('REPLAY · RECORDED MARKET DATA')
    await user.selectOptions(screen.getByLabelText('Market hours'), 'EXTENDED')
    await user.selectOptions(screen.getByLabelText('Execution mode'), 'LIVE')
    await user.selectOptions(screen.getByLabelText('Broker environment'), 'CERT')

    await waitFor(() => {
      const requestedUrl = String(fetchSpy.mock.calls.at(-1)?.[0])
      expect(requestedUrl).toContain('marketHours=EXTENDED')
      expect(requestedUrl).toContain('executionMode=LIVE')
      expect(requestedUrl).toContain('brokerEnvironment=CERT')
    })
    expect(screen.getByText('LIVE REQUESTED · LOCKED')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'LIVE LOCKED' })).toBeDisabled()
  })

  it('rejects a cross-origin projection instead of falling back to fake data', async () => {
    window.history.replaceState({}, '', '/?source=https://example.com/market.json')
    const fetchSpy = vi.spyOn(globalThis, 'fetch')
    render(<App />)

    expect(await screen.findByText('Market data unavailable')).toBeInTheDocument()
    expect(screen.getByText(/must use the same origin/i)).toBeInTheDocument()
    expect(fetchSpy).not.toHaveBeenCalled()
  })

  it('fails closed when an authoritative projection violates the runtime contract', async () => {
    const invalid = marketOnlyTestView()
    invalid.actual = []
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => invalid,
    } as Response)

    render(<App />)

    expect(await screen.findByText('Market data unavailable')).toBeInTheDocument()
    expect(screen.getByText(/failed its runtime contract/i)).toBeInTheDocument()
  })

  it('rejects incomplete comparison pairs instead of inventing an option path', async () => {
    const incomplete = structuredClone(authoritativeTestView)
    incomplete.contracts = incomplete.contracts.filter((contract) => contract.comparisonPairId !== 'test-pair-atm' || contract.side === 'CALL')
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => incomplete,
    } as Response)

    render(<App />)

    expect(await screen.findByText('Market data unavailable')).toBeInTheDocument()
    expect(screen.getByText(/failed its runtime contract/i)).toBeInTheDocument()
    expect(screen.queryByText('CALL P&L')).not.toBeInTheDocument()
  })

  it('accepts the live session engine scenario-evaluated option availability status', async () => {
    const liveModeled = structuredClone(authoritativeTestView)
    liveModeled.availability.options = 'SCENARIO_EVALUATED'
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => liveModeled,
    } as Response)

    render(<App />)

    expect(await screen.findByText(/call target-first · 15m/i)).toBeInTheDocument()
    expect(screen.getByText(/put target-first · 15m/i)).toBeInTheDocument()
    expect(screen.queryByText('Market data unavailable')).not.toBeInTheDocument()
  })

  it('rejects an invalid directional event probability instead of rendering false evidence', async () => {
    const invalid = authoritativeSpreadTestView()
    invalid.spreads[0].probabilityTarget = 1.01
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => invalid,
    } as Response)

    render(<App />)

    expect(await screen.findByText('Market data unavailable')).toBeInTheDocument()
    expect(screen.getByText(/failed its runtime contract/i)).toBeInTheDocument()
    expect(screen.queryByText('Distribution evidence · not an order')).not.toBeInTheDocument()
  })

  it('accepts scenario-evaluated spreads with directional path evidence', async () => {
    const view = authoritativeSpreadTestView()
    view.availability.spreads = 'SCENARIO_EVALUATED'
    for (const spread of view.spreads) {
      spread.authorityLevel = 'SCENARIO_EVALUATED'
    }
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({ ok: true, json: async () => view } as Response)

    render(<App />)

    expect((await screen.findAllByText(/SCENARIO EVALUATED/)).length).toBeGreaterThan(0)
    expect(screen.getByText('Directional path events')).toBeInTheDocument()
    expect(screen.queryByText('Market data unavailable')).not.toBeInTheDocument()
  })

  it('shows forecast compatibility as shadow evidence without changing strategy authority', async () => {
    const view = authoritativeSpreadTestView()
    const contract = view.contracts[0]
    if (!contract || !view.predictionId || !view.forecastAcceptance) throw new Error('strategy fixture is incomplete')
    const opportunity: StrategyOpportunityView = {
      opportunityId: `${contract.scenarioSetId}:LONG_CALL:${contract.contractId}`,
      strategyKey: `LONG_CALL:${contract.expiration}:${contract.contractId}`,
      candidateId: contract.candidateId,
      forecastAcceptanceId: view.forecastAcceptance.acceptanceId,
      scenarioSetId: contract.scenarioSetId,
      authorityLevel: contract.authorityLevel,
      kind: 'LONG_CALL' as const,
      expiration: contract.expiration,
      legs: [{ contractId: contract.contractId, action: 'BUY' as const, side: 'CALL' as const, strike: contract.strike, quantity: 1 }],
      probabilityTarget: contract.pTargetBeforeStopAfterCost,
      probabilityStop: null,
      expectedPnl: contract.expectedPnl,
      expectedReturnOnRisk: contract.expectedReturn,
      expectedShortfall05: null,
      maxLoss: contract.maxLoss ?? contract.ask * 100,
      maxProfit: null,
      liquidityScore: contract.liquidityScore,
      fillUncertainty: (contract.ask - contract.bid) * 100,
      rankingLabels: ['BEST_BALANCED' as const],
      rankingScore: 0.8,
      rankingPolicyVersion: 'strategy_opportunity_balanced_v1',
    }
    view.strategyOpportunities = [opportunity]
    const evidence = {
      compatibilityId: `compatibility/${view.predictionId}/${view.snapshotId}/${opportunity.candidateId}/shadow-v1`,
      forecastId: view.predictionId,
      snapshotId: view.snapshotId,
      candidateId: opportunity.candidateId,
      structureKind: opportunity.kind,
      objective: 'REACH_ECONOMIC_BREAKEVEN' as const,
      fit: 'HIGH' as const,
      disposition: 'PASS' as const,
      gateMode: 'SHADOW' as const,
      gateEligible: false,
      primaryBarrier: {
        level: 'ECONOMIC_BREAKEVEN' as const,
        side: 'UPSIDE' as const,
        price: 187.5,
        normalizedDistance: 0.8,
        horizonSeconds: 300,
        rawProbabilityTouch: 0.64,
        probabilityTouch: 0.64,
        probabilityTerminalCross: 0.48,
        touchTimeP50Seconds: 180,
        confidenceLower: null,
        confidenceUpper: null,
        authority: 'ANALYTICAL_BASELINE_UNCALIBRATED',
        modelVersion: 'TASTYCAST_BARRIER_ANALYTICAL_V1',
      },
      secondaryBarrier: null,
      reasonCodes: ['ECONOMIC_BREAKEVEN_HIGH_REACHABILITY', 'UNCALIBRATED_BARRIER_SHADOW_ONLY'],
      policyVersion: 'TASTYCAST_FORECAST_COMPATIBILITY_SHADOW_V1',
    }
    opportunity.forecastCompatibility = evidence
    view.forecastCompatibility = {
      gateMode: 'SHADOW',
      policyVersion: 'TASTYCAST_FORECAST_COMPATIBILITY_SHADOW_V1',
      authority: 'SHADOW_ONLY_UNCALIBRATED',
      observations: 1,
      passes: 1,
      shadowRejections: 0,
      indeterminate: 0,
      gateEligible: false,
      evidence: [evidence],
    }
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({ ok: true, json: async () => view } as Response)
    const user = userEvent.setup()

    render(<App />)

    await user.click(await screen.findByRole('tab', { name: /Expressions/ }))
    expect(screen.getByText('SHADOW FIT · 0 remote / 1 observed')).toBeInTheDocument()
    expect(screen.getAllByText('HIGH · SHADOW').length).toBeGreaterThanOrEqual(1)
    expect(screen.getAllByText('SCENARIO_EVALUATED').length).toBeGreaterThanOrEqual(1)
  })

  it('keeps the cockpit open when warm compatibility lags the current forecast', async () => {
    const view = structuredClone(authoritativeTestView)
    view.forecastCompatibility = {
      gateMode: 'SHADOW',
      policyVersion: 'TASTYCAST_FORECAST_COMPATIBILITY_SHADOW_V1',
      authority: 'SHADOW_ONLY_UNCALIBRATED',
      observations: 1,
      passes: 1,
      shadowRejections: 0,
      indeterminate: 0,
      gateEligible: false,
      evidence: [{
        compatibilityId: 'compatibility/stale-forecast/test-snapshot/candidate/shadow-v1',
        forecastId: 'stale-forecast',
        snapshotId: 'test-snapshot',
        candidateId: 'candidate-1',
        structureKind: 'LONG_CALL',
        objective: 'REACH_ECONOMIC_BREAKEVEN',
        fit: 'HIGH',
        disposition: 'PASS',
        gateMode: 'SHADOW',
        gateEligible: false,
        primaryBarrier: null,
        secondaryBarrier: null,
        reasonCodes: ['ECONOMIC_BREAKEVEN_HIGH_REACHABILITY'],
        policyVersion: 'TASTYCAST_FORECAST_COMPATIBILITY_SHADOW_V1',
      }],
    }
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({ ok: true, json: async () => view } as Response)

    render(<App />)

    expect(await screen.findByText('SPY')).toBeInTheDocument()
    expect(screen.queryByText('Market data unavailable')).not.toBeInTheDocument()
  })

  it('drops stale warm spreads when the current forecast abstains', () => {
    const view = authoritativeSpreadTestView()
    if (!view.forecastAcceptance) throw new Error('forecast acceptance fixture is missing')
    view.forecastAcceptance.acceptanceId = 'current-abstain-acceptance'
    view.forecastAcceptance.disposition = 'ABSTAIN'
    view.forecastAcceptance.authority = 'ABSTAIN'

    const parsed = parseAuthoritativeView(view)

    expect(parsed.spreads).toEqual([])
    expect(parsed.strategyOpportunities ?? []).toEqual([])

    const malformedCurrent = authoritativeSpreadTestView()
    if (!malformedCurrent.forecastAcceptance) throw new Error('forecast acceptance fixture is missing')
    malformedCurrent.forecastAcceptance.disposition = 'ABSTAIN'
    malformedCurrent.forecastAcceptance.authority = 'ABSTAIN'
    expect(() => parseAuthoritativeView(malformedCurrent)).toThrow(/runtime contract/)
  })

  it('still rejects malformed compatibility for the current forecast', async () => {
    const view = structuredClone(authoritativeTestView)
    view.forecastCompatibility = {
      gateMode: 'SHADOW',
      policyVersion: 'TASTYCAST_FORECAST_COMPATIBILITY_SHADOW_V1',
      authority: 'SHADOW_ONLY_UNCALIBRATED',
      observations: 1,
      passes: 1,
      shadowRejections: 0,
      indeterminate: 0,
      gateEligible: false,
      evidence: [],
    }
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({ ok: true, json: async () => view } as Response)

    render(<App />)

    expect(await screen.findByText('Market data unavailable')).toBeInTheDocument()
    expect(screen.getByText(/failed its runtime contract/i)).toBeInTheDocument()
  })

  it('hides legacy expressions and spreads when the forecast gate is missing', async () => {
    const view = authoritativeSpreadTestView()
    view.forecastAcceptance = undefined
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({ ok: true, json: async () => view } as Response)
    const user = userEvent.setup()

    render(<App />)

    expect(await screen.findByText('Not published')).toBeInTheDocument()
    expect(screen.getByRole('tab', { name: /^Expressions 0$/ })).toBeInTheDocument()
    expect(screen.getByRole('tab', { name: /^Spreads 0$/ })).toBeInTheDocument()
    await user.click(screen.getByRole('tab', { name: /^Spreads 0$/ }))
    expect(screen.getByText('Defined-risk optimizer unavailable')).toBeInTheDocument()
  })

  it('rejects a forecast acceptance total that does not match its components', async () => {
    const view = structuredClone(authoritativeTestView)
    if (!view.forecastAcceptance) throw new Error('test fixture is missing forecast acceptance')
    view.forecastAcceptance.overallScore = 0.99
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({ ok: true, json: async () => view } as Response)

    render(<App />)

    expect(await screen.findByText('Market data unavailable')).toBeInTheDocument()
    expect(screen.getByText(/failed its runtime contract/i)).toBeInTheDocument()
  })

  it('rejects a connected state without complete broker latency evidence', async () => {
    const invalid = authoritativeConnectedSimTestView()
    invalid.operatingContext.measuredAt = null
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => invalid,
    } as Response)

    render(<App />)

    expect(await screen.findByText('Market data unavailable')).toBeInTheDocument()
    expect(screen.getByText(/failed its runtime contract/i)).toBeInTheDocument()
  })

  it('labels an unavailable authoritative projection without claiming replay health', async () => {
    const unavailable = marketOnlyTestView()
    unavailable.provenance.dataState = 'UNAVAILABLE'
    unavailable.operatingContext.connectionState = 'DISCONNECTED'
    vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      json: async () => unavailable,
    } as Response)

    render(<App />)

    expect(await screen.findByText('UNAVAILABLE · AUTHORITATIVE DATA MISSING')).toBeInTheDocument()
    expect(screen.getByText('DISCONNECTED')).toBeInTheDocument()
    expect(screen.queryByText('Replay verified')).not.toBeInTheDocument()
  })
})
