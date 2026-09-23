import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'
import { OperatingContextControl } from '../src/components/OperatingContextControl'
import type { OperatingContextView } from '../src/domain/view'

const connected: OperatingContextView = {
  marketHours: 'NORMAL',
  executionMode: 'SIM',
  brokerEnvironment: 'PROD',
  connectionState: 'CONNECTED',
  latencyMs: 12.4,
  latencySource: 'BROKER_ROUND_TRIP',
  measuredAt: '2026-09-16T04:00:00Z',
}

describe('operating context controls', () => {
  it('shows authoritative connectivity and broker round-trip latency', () => {
    render(<OperatingContextControl active={connected} requested={null} onRequest={() => undefined} onReset={() => undefined} />)
    expect(screen.getByText('CONNECTED')).toBeInTheDocument()
    expect(screen.getByText('12 ms')).toBeInTheDocument()
    expect(screen.getByLabelText('Market hours')).toBeEnabled()
  })

  it('does not accept hours changes while the producer is disconnected', () => {
    const disconnected = { ...connected, connectionState: 'DISCONNECTED' as const, latencyMs: null, marketHours: 'EXTENDED' as const }
    render(<OperatingContextControl active={disconnected} requested={null} onRequest={() => undefined} onReset={() => undefined} />)
    expect(screen.getByText('DISCONNECTED')).toBeInTheDocument()
    expect(screen.getByLabelText('Market hours')).toBeDisabled()
    expect(screen.getByDisplayValue('Extended hours')).toBeInTheDocument()
  })

  it('allows every context dimension to be requested without treating LIVE as armed', async () => {
    const onRequest = vi.fn()
    const onReset = vi.fn()
    const requested = { marketHours: 'EXTENDED', executionMode: 'LIVE', brokerEnvironment: 'CERT' } as const
    const user = userEvent.setup()
    render(<OperatingContextControl active={connected} requested={requested} onRequest={onRequest} onReset={onReset} />)

    expect(screen.getByDisplayValue('Extended hours')).toBeInTheDocument()
    expect(screen.getByDisplayValue('LIVE')).toBeInTheDocument()
    expect(screen.getByDisplayValue('CERT')).toBeInTheDocument()
    expect(screen.getByText('LIVE REQUESTED · LOCKED')).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: /LIVE REQUESTED · LOCKED/i }))
    expect(onReset).toHaveBeenCalledOnce()
  })
})
