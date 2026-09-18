import { useEffect, useRef } from 'react'
import { animateNumber } from '../animation/animateNumber'

interface AnimatedNumberProps {
  value: number
  format: (value: number) => string
  className?: string
}

export function AnimatedNumber({ value, format, className }: AnimatedNumberProps) {
  const ref = useRef<HTMLSpanElement>(null)
  useEffect(() => {
    if (!ref.current) return
    const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches
    return animateNumber(ref.current, value, format, reducedMotion)
  }, [format, value])
  return <span ref={ref} className={className}>{format(value)}</span>
}
