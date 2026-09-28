import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'
import { parseAuthoritativeView } from '../src/adapters/authoritativeAdapter'
import { Cockpit } from '../src/components/Cockpit'
import { controlPlaneTestView, marketOnlyTestView } from './support/authoritativeView'

describe('Cockpit', () => {
  it('shows an empty state when the producer has no control plane', () => {
    render(<Cockpit positions={[]} onClose={() => undefined} />)
    expect(screen.getByText('Instruments unavailable')).toBeInTheDocument()
    expect(screen.getByText(/Control-plane evidence unavailable/)).toBeInTheDocument()
  })

  it('renders sensor provenance tags in the cockpit header', () => {
    const control = controlPlaneTestView()
    control.sensor = {
      version: 'TASTY6_MARKET_SENSOR_V2',
      selectorVersion: 'TASTY6_STRATEGY_SELECTOR_V2_DEFINED_RISK',
      symbol: 'SPY',
      asOf: '2026-09-21T16:00:00Z',
      metricsCachedAt: '2026-09-21T15:58:00Z',
      metricsFresh: true,
      direction: 'Neutral',
      directionScore: 4,
      volLevel: 'High',
      volTrend: 'Rich',
      event: 'None',
      tradable: true,
      shock: false,
      sizeMult: 1,
      noTrade: false,
      primaryTemplateId: 'IRON_CONDOR_INTRADAY',
      alternateTemplateId: 'IRON_BUTTERFLY_INTRADAY',
      evidence: {
        ivRank: 'REAL',
        ivMinusHv: 'REAL',
        liquidity: 'REAL',
        earnings: 'REAL',
        macro: 'REAL',
        dailyTrend: 'PROXY',
        momentumAtr: 'MISSING',
        indexContext: 'REAL',
        vix: 'REAL',
        tradability: 'REAL',
      },
      reasons: ['SELECT_IRON_CONDOR_INTRADAY'],
    }
    const view = marketOnlyTestView()
    view.controlPlane = control
    expect(parseAuthoritativeView(view).controlPlane?.sensor?.primaryTemplateId).toBe('IRON_CONDOR_INTRADAY')
    render(<Cockpit control={control} positions={[]} onClose={() => undefined} />)
    expect(screen.getByLabelText('Market sensor')).toBeInTheDocument()
    expect(screen.getByText('IV REAL')).toBeInTheDocument()
    expect(screen.getByText('DAILY PROXY')).toBeInTheDocument()
    expect(screen.getAllByText('IRON_CONDOR_INTRADAY').length).toBeGreaterThan(0)
  })

  it('renders published forecast-trade knobs and keeps commands reason-gated', async () => {
    const user = userEvent.setup()
    render(<Cockpit control={controlPlaneTestView()} positions={[]} onClose={() => undefined} />)
    expect(screen.getByRole('heading', { name: 'Cockpit' })).toBeInTheDocument()
    expect(screen.getAllByText('TASTY6_FORECAST_TRADE_POLICY_V2_DIRECTIONAL_BREAKOUT').length).toBeGreaterThan(0)
    expect(screen.getByText('180–900s')).toBeInTheDocument()
    expect(screen.getByText('No session overlay. Compiled defaults are in force for new SIM entries.')).toBeInTheDocument()
    const pause = screen.getByRole('button', { name: 'Pause New SIM Entries' })
    expect(pause).toBeDisabled()
    await user.type(screen.getByPlaceholderText('Required audit reason'), 'tune session')
    expect(pause).toBeEnabled()
  })

  it('accepts optional forecast-trade fields and rejects a malformed overlay', () => {
    const view = marketOnlyTestView()
    view.controlPlane = controlPlaneTestView()
    expect(parseAuthoritativeView(view).controlPlane?.policy.forecastTrade?.holdCeilingSeconds).toBe(900)
    const illegal = structuredClone(view)
    illegal.controlPlane!.policy.overlay = { present: 'yes' as unknown as boolean }
    expect(() => parseAuthoritativeView(illegal)).toThrow(/runtime contract/)
  })

  it('shows the concrete reasons keeping the Wave magazine from arming', () => {
    const control = controlPlaneTestView()
    control.fastEntry = {
      runtimeVersion: 'FAST_WAVE_RUNTIME_V3_DIRECTIONAL_BREAKOUT_SIM',
      activationState: 'SIM_LEARNING_ACTIVE',
      focus: { watch: ['SPY'], hot: ['SPY'], attack: [], allocator_version: 'test-focus-v1' },
      oiLandscapeSymbols: ['SPY'],
      magazineGeneration: 'test-generation',
      magazineBuiltAt: '2026-09-21T16:00:00Z',
      armed: 0,
      staged: 0,
      blocked: 8,
      blockReasons: { CACHED_VETO_CLOSED: 4, NON_POSITIVE_EXPECTED_PNL: 4 },
      decisionTraces: [{
        schemaVersion: 1,
        symbol: 'SPY',
        observedAt: '2026-09-21T16:00:01Z',
        disposition: 'CANDIDATE_BLOCKED',
        stages: [
          { lane: 'ATTENTION', stage: 'ATTACK', status: 'WAITING', enteredAt: '2026-09-21T16:00:00Z', lastEvaluatedAt: '2026-09-21T16:00:01Z', exitedAt: null, reasonCodes: ['NOT_IN_ATTACK_LANE'], facts: [], sourceIds: [], policyVersion: 'test-focus-v1' },
          { lane: 'WAVE', stage: 'TRIGGERED', status: 'WAITING', enteredAt: '2026-09-21T16:00:00Z', lastEvaluatedAt: '2026-09-21T16:00:01Z', exitedAt: null, reasonCodes: ['PERSISTENCE_NOT_MET'], facts: [{ name: 'persistence', observed: 750, required: 1000, unit: 'ms', value: null }], sourceIds: ['trigger-1'], policyVersion: 'trigger-v1' },
          { lane: 'WARM', stage: 'ARMED', status: 'BLOCKED', enteredAt: '2026-09-21T16:00:00Z', lastEvaluatedAt: '2026-09-21T16:00:01Z', exitedAt: null, reasonCodes: ['NO_FRESH_ARMED_TICKET'], facts: [], sourceIds: [], policyVersion: 'magazine-v1' },
          { lane: 'FIRE', stage: 'FIRE_ELIGIBLE', status: 'NOT_REACHED', enteredAt: '2026-09-21T16:00:00Z', lastEvaluatedAt: '2026-09-21T16:00:01Z', exitedAt: null, reasonCodes: ['FIRE_GATE_NOT_REACHED'], facts: [], sourceIds: [], policyVersion: 'fire-v1' },
          { lane: 'EXECUTION', stage: 'SUBMITTED', status: 'NOT_REACHED', enteredAt: '2026-09-21T16:00:00Z', lastEvaluatedAt: '2026-09-21T16:00:01Z', exitedAt: null, reasonCodes: ['SUBMISSION_NOT_REACHED'], facts: [], sourceIds: [], policyVersion: 'sim-v1' },
        ],
        recentTransitions: [],
        candidates: [{
          stagedCandidateId: 'staged-1', armedTicketId: null, direction: 'UP', structure: 'BULL_CALL_DEBIT', state: 'BLOCKED', quoteAgeMs: 1200, greeksAgeMs: 180000, considerAgeMs: 500, expectedNetEdge: 0.12,
          blockers: [{ code: 'CACHED_VETO_CLOSED', class: 'POLICY', lane: 'WARM', stage: 'ARMED', facts: [], retryCondition: null, sourceId: 'staged-1', policyVersion: 'magazine-v1' }],
          primaryBlocker: { code: 'CACHED_VETO_CLOSED', class: 'POLICY', lane: 'WARM', stage: 'ARMED', facts: [], retryCondition: null, sourceId: 'staged-1', policyVersion: 'magazine-v1' },
        }],
        blockers: [{ code: 'PERSISTENCE_NOT_MET', class: 'TRIGGER', lane: 'WAVE', stage: 'TRIGGERED', facts: [{ name: 'persistence', observed: 750, required: 1000, unit: 'ms', value: null }], retryCondition: 'WAIT_FOR_PERSISTENT_IGNITION', sourceId: 'trigger-1', policyVersion: 'trigger-v1' }],
        primaryBlocker: { code: 'PERSISTENCE_NOT_MET', class: 'TRIGGER', lane: 'WAVE', stage: 'TRIGGERED', facts: [{ name: 'persistence', observed: 750, required: 1000, unit: 'ms', value: null }], retryCondition: 'WAIT_FOR_PERSISTENT_IGNITION', sourceId: 'trigger-1', policyVersion: 'trigger-v1' },
        nextCondition: 'WAIT_FOR_PERSISTENT_IGNITION',
        lineage: { sourceSnapshotId: 'snapshot-1', actionSnapshotId: null, waveId: null, magazineGenerationId: 'test-generation', stagedCandidateId: 'staged-1', armedTicketId: null, hotTriggerId: 'trigger-1', fireDecisionId: null, candidateId: null, orderId: null, positionId: null },
        policyVersions: { trace: 'trace-v1' },
        traceComplete: true,
        authority: 'DIAGNOSTIC_READ_MODEL_NO_EXECUTION_AUTHORITY',
      }],
      warmBuildInFlight: false,
      warmBuildFailures: 0,
      pendingTraceAudits: 0,
      traceAuditOverflows: 0,
      medianRawCrossingToQualifiedMs: null,
      p95IngestToDecisionMs: null,
      p99HotEvaluationMicros: null,
      p95DecisionToSubmitMs: null,
      fireDecisions: 0,
      shadowEligible: 0,
      simSubmissions: 0,
      authority: 'SHADOW_ONLY_NO_EXECUTION_AUTHORITY',
    }
    const view = marketOnlyTestView()
    view.controlPlane = control
    expect(parseAuthoritativeView(view).controlPlane?.fastEntry?.blockReasons.CACHED_VETO_CLOSED).toBe(4)
    render(<Cockpit control={control} positions={[]} onClose={() => undefined} />)
    expect(screen.getAllByText('CACHED VETO CLOSED').length).toBeGreaterThan(0)
    expect(screen.getByText('NON POSITIVE EXPECTED PNL')).toBeInTheDocument()
    expect(screen.getByText('Why no trade? · authoritative decision trace')).toBeInTheDocument()
    expect(screen.getAllByText('PERSISTENCE NOT MET').length).toBeGreaterThan(0)
    expect(screen.getByText('persistence: 750 / 1,000 ms')).toBeInTheDocument()
  })

  it('queues an audited pause with the published operator endpoint', async () => {
    const user = userEvent.setup()
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      text: async () => JSON.stringify({ status: 'QUEUED' }),
    } as Response)
    render(<Cockpit control={controlPlaneTestView()} positions={[]} onClose={() => undefined} />)
    await user.type(screen.getByPlaceholderText('Required audit reason'), 'pause while inspecting funnel')
    await user.click(screen.getByRole('button', { name: 'Pause New SIM Entries' }))
    expect(fetchSpy).toHaveBeenCalledWith('/operator-api/commands', expect.objectContaining({ method: 'POST' }))
    const body = JSON.parse(String(fetchSpy.mock.calls[0][1]?.body))
    expect(body).toMatchObject({
      runId: 'test-run',
      command: 'PAUSE_NEW_ENTRIES',
      reason: 'pause while inspecting funnel',
    })
    expect(await screen.findByText(/Command queued/)).toBeInTheDocument()
    fetchSpy.mockRestore()
  })

  it('queues SET_SIM_OVERLAY with the drafted execution knobs', async () => {
    const user = userEvent.setup()
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      text: async () => JSON.stringify({ status: 'QUEUED' }),
    } as Response)
    render(<Cockpit control={controlPlaneTestView()} positions={[]} onClose={() => undefined} />)
    await user.type(screen.getByPlaceholderText('Required audit reason'), 'tighten liquidity this session')
    const apply = screen.getByRole('button', { name: 'Apply SIM overlay' })
    expect(apply).toBeEnabled()
    await user.click(apply)
    const body = JSON.parse(String(fetchSpy.mock.calls[0][1]?.body))
    expect(body.command).toBe('SET_SIM_OVERLAY')
    expect(body.payload.maximumOpenPositions).toBe(5)
    expect(body.payload.maximumDailySelectedOrders).toBe(10_000)
    expect(body.payload.minimumEntryStopHeadroomReturnOnRisk).toBe(0.05)
    expect(body.payload.forecastTrade.invalidationMarks).toBe(2)
    expect(body.payload.forecastTrade.invalidationGraceSeconds).toBe(90)
    expect(body.payload.forecastTrade.holdFloorSeconds).toBe(180)
    expect(body.payload.forecastTrade.ranking).toEqual({
      expectedValue: 0.45,
      directionalEdge: 0.20,
      returnOnRisk: 0.25,
      liquidity: 0.10,
    })
    expect(screen.getByRole('button', { name: 'Clear overlay' })).toBeDisabled()
    fetchSpy.mockRestore()
  })
})
