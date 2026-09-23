import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { render, screen } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import { ForecastCenter } from '../src/components/ForecastCenter'
import { ResearchDashboard } from '../src/components/ResearchDashboard'
import { parseAuthoritativeView } from '../src/adapters/authoritativeAdapter'
import type { V4ForecastCenterView } from '../src/domain/view'
import { marketOnlyTestView } from './support/authoritativeView'

const center = (): V4ForecastCenterView => ({
  schemaVersion: 1,
  status: 'RESEARCH_ONLY',
  authority: 'RESEARCH_ONLY_NO_PROMOTION_AUTHORITY',
  pruningAuthorized: false,
  liveTradingAuthority: 'NONE',
  generatedAt: '2026-09-20T15:00:00Z',
  symbol: 'AMD',
  decisionTimestamp: '2026-09-20T14:35:00Z',
  parentForecastId: 'forecast-1',
  horizonSeconds: 300,
  models: [
    {
      modelId: 'A0',
      name: 'Analytical first-passage',
      status: 'AVAILABLE',
      authority: 'ANALYTICAL_BASELINE_UNCALIBRATED',
      probabilityTouch: 0.42,
      skillStatus: 'REVIEWABLE',
      uniqueDays: 12,
      sampleCount: 400,
      meanBrier: 0.18,
      brierSkillVsBestIncumbent: 0,
      bestIncumbentModelId: 'A0',
    },
    {
      modelId: 'A1',
      name: 'Empirical discrete hazard',
      status: 'UNAVAILABLE',
      authority: 'SHADOW_ONLY_UNCALIBRATED',
      probabilityTouch: null,
      skillStatus: 'WARMING',
      uniqueDays: 6,
      sampleCount: 80,
      meanBrier: 0.16,
      brierSkillVsBestIncumbent: 0.05,
      bestIncumbentModelId: 'A0',
    },
    {
      modelId: 'A2',
      name: 'Conditional stump hazard',
      status: 'UNAVAILABLE',
      authority: 'SHADOW_ONLY_NO_PRUNING_AUTHORITY',
      probabilityTouch: null,
      skillStatus: null,
      uniqueDays: null,
      sampleCount: null,
      meanBrier: null,
      brierSkillVsBestIncumbent: null,
      bestIncumbentModelId: null,
    },
    {
      modelId: 'A3',
      name: 'Current shadow router',
      status: 'UNAVAILABLE',
      authority: 'SHADOW_ONLY_NO_PRUNING_AUTHORITY',
      probabilityTouch: null,
      skillStatus: null,
      uniqueDays: null,
      sampleCount: null,
      meanBrier: null,
      brierSkillVsBestIncumbent: null,
      bestIncumbentModelId: null,
    },
    {
      modelId: 'A4',
      name: 'Current competing-risk model',
      status: 'AVAILABLE',
      authority: 'SHADOW_ONLY_NO_EXECUTION_AUTHORITY',
      probabilityTouch: 0.52,
      skillStatus: 'INSUFFICIENT',
      uniqueDays: 2,
      sampleCount: 10,
      meanBrier: 0.22,
      brierSkillVsBestIncumbent: -0.1,
      bestIncumbentModelId: 'A0',
    },
    {
      modelId: 'A5',
      name: 'Current joint price/IV challenger',
      status: 'AVAILABLE',
      authority: 'SHADOW_ONLY_NO_SCENARIO_AUTHORITY',
      probabilityTouch: null,
      skillStatus: null,
      uniqueDays: null,
      sampleCount: null,
      meanBrier: null,
      brierSkillVsBestIncumbent: null,
      bestIncumbentModelId: null,
    },
  ],
  competingRisk: { targetFirst: 0.52, stopFirst: 0.18, neither: 0.3 },
  ivForecast: { atmIvChange: 0.12, skewChange: -0.04 },
  skill: { trainingCutoffDate: '2026-09-19', evidenceDays: 12 },
  campaign: {
    present: true,
    campaignId: 'TASTYCAST_V4_TEST_CAMPAIGN',
    assignedLifecycle: 'REVIEWABLE',
    eValue: 4.2,
    anytimeValidRejectNull: false,
    brierSkillVsBest: 0.08,
  },
})

describe('ForecastCenter', () => {
  it('labels the panel as research-only and does not authorize pruning', () => {
    render(<ForecastCenter center={center()} />)
    expect(screen.getByText('RESEARCH ONLY')).toBeInTheDocument()
    expect(screen.getByText('STRIKE PRUNING NOT AUTHORIZED')).toBeInTheDocument()
    expect(screen.getByText('NONE')).toBeInTheDocument()
    expect(screen.getByText('A0 · Analytical first-passage')).toBeInTheDocument()
    expect(screen.getByText('Target first')).toBeInTheDocument()
    expect(screen.getByText('4.20')).toBeInTheDocument()
  })

  it('renders on the Research dashboard without a completed trade report', () => {
    const view = marketOnlyTestView()
    view.symbol = 'AMD'
    view.v4ForecastCenter = center()
    render(<ResearchDashboard view={view} />)
    expect(screen.getByText('Forecast Center · frozen controls A0–A5')).toBeInTheDocument()
    expect(screen.getByText('NO PROMOTION AUTHORITY')).toBeInTheDocument()
  })
})

describe('authoritative V4 Forecast Center contract', () => {
  it('accepts IEEE probability overshoot instead of blanking the lab', () => {
    const view = marketOnlyTestView()
    view.modelUpProbability = 1.0000000000000002
    expect(parseAuthoritativeView(view).modelUpProbability).toBeCloseTo(1)
  })

  it('accepts the public replay fallback view', () => {
    const view = JSON.parse(
      readFileSync(resolve(process.cwd(), 'public/replay-view.json'), 'utf8'),
    ) as unknown
    const parsed = parseAuthoritativeView(view)
    expect(parsed.research?.status).toBe('LIVE_SESSION_RESEARCH_UNVALIDATED')
    expect(parsed.discoveryUniverse?.[0]).toBe('SPY')
    expect(parsed.discoveryUniverse).toContain('AMD')
  })

  it('accepts the recorded AMD detail projection used as a search fallback', () => {
    const view = JSON.parse(
      readFileSync(resolve(process.cwd(), 'public/views/AMD.json'), 'utf8'),
    ) as unknown
    expect(parseAuthoritativeView(view).symbol).toBe('AMD')
  })

  it('rejects a discovery universe that is empty, duplicated, or not a ticker', () => {
    const view = marketOnlyTestView()
    view.discoveryUniverse = ['SPY', 'AMD']
    expect(parseAuthoritativeView(view).discoveryUniverse).toEqual(['SPY', 'AMD'])
    const empty = structuredClone(view)
    empty.discoveryUniverse = []
    expect(() => parseAuthoritativeView(empty)).toThrow(/runtime contract/)
    const duplicated = structuredClone(view)
    duplicated.discoveryUniverse = ['SPY', 'SPY']
    expect(() => parseAuthoritativeView(duplicated)).toThrow(/runtime contract/)
    const invalid = structuredClone(view)
    invalid.discoveryUniverse = ['spy']
    expect(() => parseAuthoritativeView(invalid)).toThrow(/runtime contract/)
  })

  it('accepts a research-only center and rejects pruning authorization', () => {
    const view = marketOnlyTestView()
    view.symbol = 'AMD'
    view.v4ForecastCenter = center()
    expect(parseAuthoritativeView(view).v4ForecastCenter?.authority).toBe(
      'RESEARCH_ONLY_NO_PROMOTION_AUTHORITY',
    )
    const illegal = structuredClone(view)
    illegal.v4ForecastCenter = { ...center(), pruningAuthorized: true as false }
    expect(() => parseAuthoritativeView(illegal)).toThrow(/runtime contract/)
  })
})
