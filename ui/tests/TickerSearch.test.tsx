import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'
import { TickerSearch, searchUniverse } from '../src/components/TickerSearch'

describe('ticker search', () => {
  it('submits an exact universe ticker for forecast', async () => {
    const onSelect = vi.fn()
    const user = userEvent.setup()
    render(<TickerSearch current="SPY" universe={['SPY', 'AMD', 'QQQ']} onSelect={onSelect} />)

    await user.type(screen.getByRole('textbox', { name: 'Ticker' }), 'amd')
    await user.click(screen.getByRole('button', { name: 'Forecast' }))

    expect(onSelect).toHaveBeenCalledWith('AMD')
  })

  it('rejects tickers outside the published universe', async () => {
    const onSelect = vi.fn()
    const user = userEvent.setup()
    render(<TickerSearch current="SPY" universe={['SPY', 'AMD']} onSelect={onSelect} />)

    await user.type(screen.getByRole('textbox', { name: 'Ticker' }), 'ZZZ')
    await user.click(screen.getByRole('button', { name: 'Forecast' }))

    expect(onSelect).not.toHaveBeenCalled()
    expect(screen.getByRole('status')).toHaveTextContent('ZZZ is not in the published discovery universe')
  })

  it('forecasts the current symbol when the field is empty', async () => {
    const onSelect = vi.fn()
    const user = userEvent.setup()
    render(<TickerSearch current="SPY" universe={['SPY', 'AMD']} onSelect={onSelect} />)

    await user.click(screen.getByRole('button', { name: 'Forecast' }))

    expect(onSelect).toHaveBeenCalledWith('SPY')
  })
})

describe('searchUniverse', () => {
  it('dedupes and keeps allowlist order ahead of movers', () => {
    expect(searchUniverse(['spy', 'AMD', 'bad ticker', 'SPY'], ['QQQ', 'AMD'])).toEqual(['QQQ', 'AMD', 'SPY'])
  })
})
