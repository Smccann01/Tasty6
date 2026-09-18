import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it } from 'vitest'
import { SpreadLab } from '../src/components/SpreadLab'
import { authoritativeSpreadTestView, marketOnlyTestView } from './support/authoritativeView'

describe('defined-risk Spread Lab', () => {
  it('does not invent spreads when the authoritative layer is unavailable', () => {
    render(<SpreadLab view={marketOnlyTestView()} />)
    expect(screen.getByText('Defined-risk optimizer unavailable')).toBeInTheDocument()
    expect(screen.getByText(/no spread evidence has been published/i)).toBeInTheDocument()
  })

  it('shows both legs, calibrated evidence, payoff zones, and ranking categories', async () => {
    const user = userEvent.setup()
    render(<SpreadLab view={authoritativeSpreadTestView()} />)

    expect(screen.getByText('Distribution evidence · not an order')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Select spread 185.0C by 190.0C' })).toBeInTheDocument()
    expect(screen.getByText('N 1,284')).toBeInTheDocument()
    expect(screen.getByLabelText('Payoff-zone probability distribution')).toBeInTheDocument()
    expect(screen.getByRole('img', { name: /payoff zones over the underlying forecast/i })).toBeInTheDocument()

    await user.click(screen.getByRole('button', { name: 'Select spread 182.5C by 187.5C' }))
    expect(screen.getByText('HIGHEST POP')).toBeInTheDocument()
  })
})
