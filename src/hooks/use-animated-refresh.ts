import { useEffect, useRef, useState } from 'react'

const iconFade = 150
const resultEnter = 240
const resultHold = 850
const resultExit = 150
const resultExitStart = iconFade + resultEnter + resultHold

export const refreshAnimation = {
  iconFade,
  resultEnter,
  resultExit,
  resultExitStart,
  restoreStart: resultExitStart + resultExit,
}

type Phase = 'idle' | 'refreshing' | 'success' | 'failure'

export function useAnimatedRefresh(action: () => Promise<void>) {
  const [phase, setPhase] = useState<Phase>('idle')
  const lockedRef = useRef(false)

  useEffect(() => {
    if (phase !== 'success' && phase !== 'failure') return
    const timer = window.setTimeout(() => {
      lockedRef.current = false
      setPhase('idle')
    }, refreshAnimation.restoreStart + iconFade)
    return () => window.clearTimeout(timer)
  }, [phase])

  const run = async () => {
    if (lockedRef.current) return
    lockedRef.current = true
    setPhase('refreshing')
    try {
      await action()
      setPhase('success')
    } catch {
      setPhase('failure')
    }
  }

  return { phase, run }
}
