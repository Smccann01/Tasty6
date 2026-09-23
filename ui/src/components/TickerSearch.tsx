import { useEffect, useMemo, useRef, useState } from 'react'

interface TickerSearchProps {
  current: string
  universe: string[]
  status?: string | null
  onSelect: (symbol: string) => void
}

export function TickerSearch({ current, universe, status, onSelect }: TickerSearchProps) {
  const [query, setQuery] = useState('')
  const [open, setOpen] = useState(false)
  const [localStatus, setLocalStatus] = useState<string | null>(null)
  const blurTimer = useRef<number>(0)
  const normalized = query.trim().toUpperCase()
  const matches = useMemo(() => {
    if (!normalized) return universe.slice(0, 8)
    return universe.filter((symbol) => symbol.startsWith(normalized)).slice(0, 8)
  }, [normalized, universe])
  const exact = universe.includes(normalized)
  const message = status || localStatus

  useEffect(() => () => window.clearTimeout(blurTimer.current), [])

  const submit = (symbol: string) => {
    const ticker = symbol.trim().toUpperCase()
    if (!universe.includes(ticker)) {
      setLocalStatus(ticker
        ? `${ticker} is not in the published discovery universe`
        : 'Enter a ticker from the published discovery universe')
      return
    }
    setLocalStatus(null)
    setQuery(ticker)
    setOpen(false)
    onSelect(ticker)
  }

  const requestForecast = () => {
    if (exact) submit(normalized)
    else if (normalized && matches[0]) submit(matches[0])
    else if (!normalized) submit(current)
    else submit(normalized)
  }

  return (
    <form
      className="ticker-search"
      aria-label="Search tickers and request a forecast"
      onSubmit={(event) => {
        event.preventDefault()
        requestForecast()
      }}
    >
      <label>
        <span>Ticker</span>
        <input
          value={query}
          onChange={(event) => {
            setQuery(event.target.value.toUpperCase())
            setLocalStatus(null)
            setOpen(true)
          }}
          onFocus={() => {
            window.clearTimeout(blurTimer.current)
            setOpen(true)
          }}
          onBlur={() => {
            blurTimer.current = window.setTimeout(() => setOpen(false), 120)
          }}
          onKeyDown={(event) => {
            if (event.key === 'Escape') setOpen(false)
          }}
          placeholder={current}
          autoComplete="off"
          spellCheck={false}
          maxLength={16}
          aria-label="Ticker"
          aria-autocomplete="list"
          aria-expanded={open}
          aria-controls="ticker-search-results"
        />
      </label>
      <button type="button" className="ticker-forecast" onClick={requestForecast}>Forecast</button>
      {open && matches.length > 0 && (
        <ul id="ticker-search-results" className="ticker-search-results" role="listbox">
          {matches.map((symbol) => (
            <li key={symbol} role="option" aria-selected={symbol === current}>
              <button
                type="button"
                className={symbol === current ? 'selected' : ''}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => submit(symbol)}
              >
                {symbol}
                {symbol === current ? <small>current</small> : <small>open</small>}
              </button>
            </li>
          ))}
        </ul>
      )}
      {message && <p className="ticker-search-status" role="status">{message}</p>}
    </form>
  )
}

export function searchUniverse(symbols: Array<string | undefined | null>, extra: string[] = []): string[] {
  const seen = new Set<string>()
  const universe: string[] = []
  for (const symbol of [...extra, ...symbols]) {
    const ticker = symbol?.trim().toUpperCase() ?? ''
    if (!ticker || seen.has(ticker) || !/^[A-Z][A-Z0-9.]{0,15}$/.test(ticker)) continue
    seen.add(ticker)
    universe.push(ticker)
  }
  return universe
}
