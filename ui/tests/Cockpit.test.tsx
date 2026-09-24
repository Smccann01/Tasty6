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

  it('renders published forecast-trade knobs and keeps commands reason-gated', async () => {
    const user = userEvent.setup()
    render(<Cockpit control={controlPlaneTestView()} positions={[]} onClose={() => undefined} />)
    expect(screen.getByRole('heading', { name: 'Cockpit' })).toBeInTheDocument()
    expect(screen.getAllByText('TASTY6_FORECAST_TRADE_POLICY_V1').length).toBeGreaterThan(0)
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
      runtimeVersion: 'FAST_WAVE_RUNTIME_V2_TWO_CLOCK',
      activationState: 'SHADOW_ONLY',
      focus: { watch: ['SPY'], hot: ['SPY'], attack: [], allocator_version: 'test-focus-v1' },
      oiLandscapeSymbols: ['SPY'],
      magazineGeneration: 'test-generation',
      magazineBuiltAt: '2026-09-21T16:00:00Z',
      armed: 0,
      staged: 0,
      blocked: 8,
      blockReasons: { MODELED_POP_BELOW_LIMIT: 4, NON_POSITIVE_EXPECTED_PNL: 4 },
      warmBuildInFlight: false,
      warmBuildFailures: 0,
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
    expect(parseAuthoritativeView(view).controlPlane?.fastEntry?.blockReasons.MODELED_POP_BELOW_LIMIT).toBe(4)
    render(<Cockpit control={control} positions={[]} onClose={() => undefined} />)
    expect(screen.getByText('MODELED POP BELOW LIMIT')).toBeInTheDocument()
    expect(screen.getByText('NON POSITIVE EXPECTED PNL')).toBeInTheDocument()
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
    await user.type(screen.getByPlaceholderText('Required audit reason'), 'tighten pop this session')
    const apply = screen.getByRole('button', { name: 'Apply SIM overlay' })
    expect(apply).toBeEnabled()
    await user.click(apply)
    const body = JSON.parse(String(fetchSpy.mock.calls[0][1]?.body))
    expect(body.command).toBe('SET_SIM_OVERLAY')
    expect(body.payload.minimumModeledProbabilityProfit).toBe(0.55)
    expect(body.payload.maximumOpenPositions).toBe(5)
    expect(body.payload.maximumDailySelectedOrders).toBe(48)
    expect(body.payload.forecastTrade.invalidationMarks).toBe(2)
    expect(body.payload.forecastTrade.invalidationGraceSeconds).toBe(90)
    expect(body.payload.forecastTrade.holdFloorSeconds).toBe(180)
    expect(body.payload.forecastTrade.ranking).toEqual({
      expectedValue: 0.35,
      probabilityProfit: 0.30,
      returnOnRisk: 0.25,
      liquidity: 0.10,
    })
    expect(screen.getByRole('button', { name: 'Clear overlay' })).toBeDisabled()
    fetchSpy.mockRestore()
  })
})
