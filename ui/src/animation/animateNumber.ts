interface AnimationState {
  value: number
  frame: number | null
}

const states = new WeakMap<Element, AnimationState>()

export function animateNumber(
  element: Element,
  target: number,
  format: (value: number) => string,
  reducedMotion: boolean,
  duration = 260,
): () => void {
  const existing = states.get(element) ?? { value: target, frame: null }
  if (existing.frame !== null) cancelAnimationFrame(existing.frame)
  if (reducedMotion || existing.value === target) {
    existing.value = target
    element.textContent = format(target)
    states.set(element, existing)
    return () => undefined
  }

  const from = existing.value
  const started = performance.now()
  const tick = (now: number) => {
    const progress = Math.min(1, (now - started) / duration)
    const eased = 1 - (1 - progress) ** 3
    existing.value = from + (target - from) * eased
    element.textContent = format(existing.value)
    if (progress < 1) existing.frame = requestAnimationFrame(tick)
    else existing.frame = null
  }
  existing.frame = requestAnimationFrame(tick)
  states.set(element, existing)
  return () => {
    if (existing.frame !== null) cancelAnimationFrame(existing.frame)
  }
}
