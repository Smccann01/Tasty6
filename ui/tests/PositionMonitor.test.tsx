import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'
import { PositionMonitor } from '../src/components/PositionMonitor'
import { parseAuthoritativeView } from '../src/adapters/authoritativeAdapter'
import { authoritativePositionTestView, controlPlaneTestView } from './support/authoritativeView'

describe('PositionMonitor', () => {
  it('queues FORCE_CLOSE_POSITION for an open SIM row', async () => {
    const view = authoritativePositionTestView()
    view.controlPlane = controlPlaneTestView()
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(true)
    const fetchSpy = vi.spyOn(globalThis, 'fetch').mockResolvedValue({
      ok: true,
      text: async () => JSON.stringify({ status: 'QUEUED' }),
    } as Response)
    render(<PositionMonitor view={parseAuthoritativeView(view)} />)
    await userEvent.click(screen.getByRole('button', { name: 'Close' }))
    const confirmClose = screen.getByRole('button', { name: 'Confirm close' })
    expect(confirmClose).toBeDisabled()
    await userEvent.type(screen.getByPlaceholderText('Required audit reason'), 'take the open profit')
    await userEvent.click(confirmClose)
    expect(confirm).toHaveBeenCalled()
    const body = JSON.parse(String(fetchSpy.mock.calls[0][1]?.body))
    expect(body).toMatchObject({
      command: 'FORCE_CLOSE_POSITION',
      targetId: 'sim-position-1',
      reason: 'take the open profit',
    })
    fetchSpy.mockRestore()
    confirm.mockRestore()
  })

  it('does not offer LIVE close while broker write is none', async () => {
    const view = authoritativePositionTestView()
    view.controlPlane = controlPlaneTestView()
    view.positions[0].source = 'LIVE'
    view.positions[0].status = 'OPEN'
    render(<PositionMonitor view={view} />)
    await userEvent.click(screen.getByRole('button', { name: /LIVE/ }))
    expect(screen.queryByRole('button', { name: 'Close' })).not.toBeInTheDocument()
  })

  it('shows the authoritative one-shot protection state on the open position', () => {
    const view = authoritativePositionTestView()
    view.positions[0].lossProtection = {
      policyVersion: 'TASTY6_ONE_SHOT_LOSS_PROTECTION_V1',
      reversalChainId: 'chain-1',
      generation: 0,
      maximumReversals: 1,
      reversalsUsed: 0,
      state: 'Primed',
      oppositeDirection: 'DOWN',
      primedCandidateId: 'bear-candidate',
      primedAt: '2026-09-26T14:30:00Z',
      watchReturnOnRisk: -0.06,
      triggerReturnOnRisk: -0.10,
      latestAdverseExcursionReturnOnRisk: null,
      recoveryTargetPnl: 2.04,
    }
    render(<PositionMonitor view={parseAuthoritativeView(view)} />)
    expect(screen.getByText(/Protection Primed · 0\/1 · DOWN @ -10%/)).toBeInTheDocument()
  })
})
