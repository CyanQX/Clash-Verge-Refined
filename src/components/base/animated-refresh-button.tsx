import { SyncRounded } from '@mui/icons-material'
import { IconButton, SvgIcon, Tooltip } from '@mui/material'
import { keyframes, styled } from '@mui/material/styles'
import { useTranslation } from 'react-i18next'

import {
  refreshAnimation,
  type useAnimatedRefresh,
} from '@/hooks/use-animated-refresh'

const { iconFade, resultEnter, resultExit, resultExitStart, restoreStart } =
  refreshAnimation

const press = keyframes`
  0%, 100% { transform: scale(1); }
  38% { transform: scale(0.92); }
`

const spin = keyframes`
  to { transform: rotate(1turn); }
`

const fadeIn = keyframes`
  from { opacity: 0; }
  to { opacity: 1; }
`

const fadeOut = keyframes`
  from { opacity: 1; visibility: visible; }
  to { opacity: 0; visibility: hidden; }
`

const resultIn = keyframes`
  from { opacity: 0; transform: scale(0.78); }
  58% { opacity: 1; transform: scale(1.13); }
  80% { transform: scale(0.97); }
  to { opacity: 1; transform: scale(1); }
`

const draw = keyframes`
  from { stroke-dashoffset: 1; }
  to { stroke-dashoffset: 0; }
`

const resultPhases = '&[data-phase="success"], &[data-phase="failure"]'
const resultFade = `${fadeOut} ${resultExit}ms ease-in ${resultExitStart}ms forwards`

const Glyphs = styled('span')({
  display: 'inline-grid',
  placeItems: 'center',
  '& > *': { gridArea: '1 / 1' },
  '& .refresh-spinner': { display: 'inline-flex', opacity: 0 },
  '&[data-phase="refreshing"]': {
    '& .refresh-idle': { opacity: 0 },
    '& .refresh-spinner': { opacity: 1 },
  },
  '&:not([data-phase="idle"])': {
    animation: `${press} 150ms ease-out`,
    '& .refresh-spin': { animation: `${spin} 850ms linear infinite` },
  },
  [resultPhases]: {
    '& .refresh-spinner': {
      animation: `${fadeOut} ${iconFade}ms ease-out both`,
    },
    '& .refresh-idle': {
      animation: `${fadeIn} ${iconFade}ms ease-out ${restoreStart}ms both`,
    },
    '& .refresh-result': {
      animation: `${resultIn} ${resultEnter}ms ease-out ${iconFade}ms both, ${resultFade}`,
      '& path': {
        strokeDasharray: 1,
        animation: `${draw} ${resultEnter}ms ease-out ${iconFade}ms both`,
      },
    },
  },
  '@media (prefers-reduced-motion: reduce)': {
    '&:not([data-phase="idle"]), &:not([data-phase="idle"]) .refresh-spin': {
      animation: 'none',
    },
    [resultPhases]: {
      '& .refresh-result': {
        animation: `${fadeIn} ${resultEnter}ms ease-out ${iconFade}ms both, ${resultFade}`,
        '& path': { animation: 'none' },
      },
    },
  },
})

const Status = styled('span')({
  position: 'absolute',
  width: 1,
  height: 1,
  overflow: 'hidden',
  clipPath: 'inset(50%)',
  whiteSpace: 'nowrap',
})

export function AnimatedRefreshButton({
  label,
  refresh: { phase, run },
}: {
  label: string
  refresh: ReturnType<typeof useAnimatedRefresh>
}) {
  const { t } = useTranslation()
  const busy = phase !== 'idle'
  const success = phase === 'success'
  const settled = success || phase === 'failure'

  return (
    <Tooltip title={label}>
      <IconButton
        size="small"
        aria-label={label}
        aria-disabled={busy}
        aria-busy={phase === 'refreshing'}
        disableRipple={busy}
        onClick={() => void run()}
      >
        <Glyphs aria-hidden="true" data-phase={phase}>
          <SyncRounded className="refresh-idle" />
          <span className="refresh-spinner">
            <SyncRounded className="refresh-spin" />
          </span>
          {settled && (
            <SvgIcon
              className="refresh-result"
              color={success ? 'success' : 'error'}
            >
              <path
                d={success ? 'm5 12 4 4L19 6' : 'm6 6 12 12M18 6 6 18'}
                fill="none"
                stroke="currentColor"
                strokeWidth={2.5}
                strokeLinecap="round"
                strokeLinejoin="round"
                pathLength={1}
              />
            </SvgIcon>
          )}
        </Glyphs>
        <Status role="status">
          {settled &&
            t(
              success
                ? 'shared.statuses.refreshComplete'
                : 'shared.statuses.refreshFailed',
            )}
        </Status>
      </IconButton>
    </Tooltip>
  )
}
