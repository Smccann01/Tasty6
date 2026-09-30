import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it } from 'vitest'
import { PredictiveChart } from '../src/components/PredictiveChart'
import { contractPairs } from '../src/domain/contractPairs'
import { authoritativePositionTestView, authoritativeTestView } from './support/authoritativeView'

describe('predictive chart health behavior', () => {
  it('renders an explicit stale overlay', () => {
    const stale = structuredClone(authoritativeTestView)
    stale.provenance.dataState = 'STALE'
    const pair = contractPairs(stale.contracts)[0]
    render(
      <PredictiveChart
        view={stale}
        callContract={pair.call}
        putContract={pair.put}
        onPause={() => undefined}
        onResume={() => undefined}
      />,
    )
    expect(screen.getByText('DATA STALE — VISUALIZATION PAUSED')).toBeInTheDocument()
  })

  it('shows one market forecast and two explicitly labeled profitability paths', () => {
    const view = structuredClone(authoritativeTestView)
    const pair = contractPairs(view.contracts)[0]
    render(
      <PredictiveChart
        view={view}
        callContract={pair.call}
        putContract={pair.put}
        onPause={() => undefined}
        onResume={() => undefined}
      />,
    )

    expect(screen.getByText('underlying forecast')).toBeInTheDocument()
    expect(screen.getByText('CALL P&L')).toBeInTheDocument()
    expect(screen.getByText('PUT P&L')).toBeInTheDocument()
    expect(screen.queryByText('call forecast')).not.toBeInTheDocument()
    expect(screen.queryByText('put forecast')).not.toBeInTheDocument()
  })

  it('renders captured strike references without claiming modeled option paths', () => {
    const view = structuredClone(authoritativeTestView)
    view.contracts = []
    view.optionChain = [
      { contractId: 'TEST-C-190', side: 'CALL', strike: 190, expiration: '2026-10-16', capturedAt: '2026-09-16T14:00:00Z' },
      { contractId: 'TEST-P-180', side: 'PUT', strike: 180, expiration: '2026-10-16', capturedAt: '2026-09-16T14:00:00Z' },
      { contractId: 'TEST-C-195', side: 'CALL', strike: 195, expiration: '2026-10-16', capturedAt: '2026-09-16T14:00:00Z' },
    ]
    render(<PredictiveChart view={view} onPause={() => undefined} onResume={() => undefined} />)

    expect(screen.getByText('CALL K 190.00')).toBeInTheDocument()
    expect(screen.getByText('PUT K 180.00')).toBeInTheDocument()
    expect(screen.getByText('3 captured strike levels')).toBeInTheDocument()
    expect(screen.getByText('OPTION P&L FANS AWAITING AUTHORITY')).toBeInTheDocument()
    expect(screen.queryByText('CALL P&L')).not.toBeInTheDocument()
  })

  it('explains why dual option fans cannot be authoritative after the regular session closes', () => {
    const view = structuredClone(authoritativeTestView)
    view.contracts = []
    view.marketState = 'Regular closed · Overnight eligible'
    view.optionChain = [
      { contractId: 'TEST-C-190', side: 'CALL', strike: 190, expiration: '2026-10-16', capturedAt: '2026-09-16T20:00:00Z' },
      { contractId: 'TEST-P-180', side: 'PUT', strike: 180, expiration: '2026-10-16', capturedAt: '2026-09-16T20:00:00Z' },
    ]

    render(<PredictiveChart view={view} onPause={() => undefined} onResume={() => undefined} />)

    expect(screen.getByText('OPTION MARKET CLOSED')).toBeInTheDocument()
    expect(screen.getByText('Dual call + put fans resume with fresh regular-session quotes and Greeks')).toBeInTheDocument()
    expect(screen.getByText('Option session closed · reference strikes only')).toBeInTheDocument()
    expect(screen.queryByText('CALL P&L')).not.toBeInTheDocument()
    expect(screen.queryByText('PUT P&L')).not.toBeInTheDocument()
  })

  it('zooms to available recent history instead of reserving an empty ten-minute region', () => {
    const view = structuredClone(authoritativeTestView)
    view.actual = [
      { minute: -1.1, price: 184.8 },
      { minute: -0.5, price: 184.9 },
      { minute: 0, price: 185 },
    ]
    const pair = contractPairs(view.contracts)[0]
    render(
      <PredictiveChart
        view={view}
        callContract={pair.call}
        putContract={pair.put}
        onPause={() => undefined}
        onResume={() => undefined}
      />,
    )

    expect(screen.getByText('-1.1m')).toBeInTheDocument()
    expect(screen.queryByText('-10m')).not.toBeInTheDocument()
  })

  it('lets the operator zoom the actual-history window without changing the forecast horizon', async () => {
    const user = userEvent.setup()
    const view = structuredClone(authoritativeTestView)
    view.actual = [
      { minute: -10, price: 184 },
      { minute: -5, price: 184.5 },
      { minute: 0, price: 185 },
    ]
    const pair = contractPairs(view.contracts, view.underlyingPrice)[0]
    render(
      <PredictiveChart
        view={view}
        callContract={pair.call}
        putContract={pair.put}
        onPause={() => undefined}
        onResume={() => undefined}
      />,
    )

    expect(screen.getByText('Past 2m')).toBeInTheDocument()
    expect(screen.getByText('-2m')).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Zoom out chart history' }))
    expect(screen.getByText('Past 5m')).toBeInTheDocument()
    expect(screen.getByText('-5m')).toBeInTheDocument()
    expect(screen.getByText('+15m')).toBeInTheDocument()
  })

  it('defaults to the fit price scale and lets the operator zoom or reset the vertical axis', async () => {
    const user = userEvent.setup()
    const view = structuredClone(authoritativeTestView)
    const pair = contractPairs(view.contracts, view.underlyingPrice)[0]
    render(
      <PredictiveChart
        view={view}
        callContract={pair.call}
        putContract={pair.put}
        onPause={() => undefined}
        onResume={() => undefined}
      />,
    )

    expect(screen.getByRole('button', { name: 'Reset chart price zoom to fit' })).toHaveTextContent('Price Fit')
    expect(screen.getByText('Fit price view · auto tracking')).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Zoom in chart price' }))
    expect(screen.getByRole('button', { name: 'Reset chart price zoom to fit' })).toHaveTextContent('Price Near')
    await user.click(screen.getByRole('button', { name: 'Zoom in chart price' }))
    expect(screen.getByRole('button', { name: 'Reset chart price zoom to fit' })).toHaveTextContent('Price Tight')
    expect(screen.getByText('Tight price view locked · drag chart vertically')).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Reset chart price zoom to fit' }))
    expect(screen.getByRole('button', { name: 'Reset chart price zoom to fit' })).toHaveTextContent('Price Fit')
    expect(screen.getByText('Fit price view · auto tracking')).toBeInTheDocument()
  })

  it('keeps a tight price viewport stable when a newer projection arrives', async () => {
    const user = userEvent.setup()
    const view = structuredClone(authoritativeTestView)
    const pair = contractPairs(view.contracts, view.underlyingPrice)[0]
    const chart = (
      currentView: typeof view,
    ) => (
      <PredictiveChart
        view={currentView}
        callContract={pair.call}
        putContract={pair.put}
        onPause={() => undefined}
        onResume={() => undefined}
      />
    )
    const { container, rerender } = render(chart(view))
    await user.click(screen.getByRole('button', { name: 'Zoom in chart price' }))
    await user.click(screen.getByRole('button', { name: 'Zoom in chart price' }))
    const labelsBefore = [...container.querySelectorAll('.axis-label:not(.pnl-axis)')].map((node) => node.textContent)

    const update = structuredClone(view)
    update.underlyingPrice += 0.18
    update.actual = update.actual.map((point) => ({ ...point, price: point.price + 0.18 }))
    update.forecast = update.forecast.map((point) => ({
      ...point,
      p10: point.p10 + 0.18,
      p25: point.p25 + 0.18,
      p50: point.p50 + 0.18,
      p75: point.p75 + 0.18,
      p90: point.p90 + 0.18,
    }))
    rerender(chart(update))

    expect([...container.querySelectorAll('.axis-label:not(.pnl-axis)')].map((node) => node.textContent)).toEqual(labelsBefore)
    expect(screen.getByText('Tight price view locked · drag chart vertically')).toBeInTheDocument()
  })

  it('overlays the selected open trade, exit thresholds, and causal probability maturity', () => {
    const view = authoritativePositionTestView()
    const pair = contractPairs(view.contracts)[0]
    render(
      <PredictiveChart
        view={view}
        callContract={pair.call}
        putContract={pair.put}
        position={view.positions[0]}
        onPause={() => undefined}
        onResume={() => undefined}
      />,
    )

    expect(screen.getByRole('region', { name: 'Selected open trade maturity' })).toBeInTheDocument()
    expect(screen.getByText('Directional edge')).toBeInTheDocument()
    expect(screen.getByText('53.8%')).toBeInTheDocument()
    expect(screen.getByText(/Target first 53.8% · stop first 17.3%/)).toBeInTheDocument()
    expect(screen.getByText('BUY 185.0C')).toBeInTheDocument()
    expect(screen.getByText('SELL 190.0C')).toBeInTheDocument()
    expect(screen.getByText('TARGET +30%')).toBeInTheDocument()
    expect(screen.getByText('STOP -20%')).toBeInTheDocument()
    expect(screen.getByText('OPEN TRADE +13%')).toBeInTheDocument()
    expect(screen.getByText('Scratch review')).toBeInTheDocument()
    expect(screen.getByText(/hard ceiling unavailable from this producer/)).toBeInTheDocument()
  })

  it('separates the soft scratch review from the unconditional hard exit', () => {
    const view = authoritativePositionTestView()
    view.positions[0].hardExitDeadline = '2026-09-16T01:05:00Z'
    const pair = contractPairs(view.contracts)[0]
    render(
      <PredictiveChart
        view={view}
        callContract={pair.call}
        putContract={pair.put}
        position={view.positions[0]}
        onPause={() => undefined}
        onResume={() => undefined}
      />,
    )

    expect(screen.getByText('Hard-exit remaining')).toBeInTheDocument()
    expect(screen.getByText(/hard exit/)).toBeInTheDocument()
    expect(screen.getByText(/scratch review/)).toBeInTheDocument()
  })
})
