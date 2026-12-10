import {
  LocationOnOutlined,
  VisibilityOffOutlined,
  VisibilityOutlined,
} from '@mui/icons-material'
import {
  Box,
  Button,
  FormControlLabel,
  IconButton,
  Skeleton,
  Switch,
  Typography,
} from '@mui/material'
import {
  memo,
  useCallback,
  useEffect,
  useEffectEvent,
  useRef,
  useState,
} from 'react'
import { useTranslation } from 'react-i18next'

import { AnimatedRefreshButton } from '@/components/base'
import { useAnimatedRefresh } from '@/hooks/use-animated-refresh'
import { useLocalStorage } from '@/hooks/use-local-storage'
import { getPublicIpDetails, probePublicIp } from '@/services/api'
import { useQuery } from '@/services/query-client'
import getSystem from '@/utils/get-system'

import { EnhancedCard } from './enhanced-card'

const IP_REFRESH_INTERVAL = 2000
const isWindows = getSystem() === 'windows'

type IpDetailsRequest = {
  ip: string
  controller: AbortController
  result: ReturnType<typeof getPublicIpDetails>
}

const InfoItem = memo(({ label, value }: { label: string; value?: string }) => {
  const { t } = useTranslation()
  return (
    <Box sx={{ mb: 0.7, display: 'flex', alignItems: 'flex-start', gap: 0.5 }}>
      <Typography variant="body2" color="text.secondary" sx={{ flexShrink: 0 }}>
        {label}:
      </Typography>
      <Typography variant="body2" sx={{ overflowWrap: 'anywhere' }}>
        {value || t('home.components.ipInfo.labels.unknown')}
      </Typography>
    </Box>
  )
})

const getCountryFlag = (countryCode?: string) => {
  if (!countryCode || !/^[a-z]{2}$/i.test(countryCode)) return ''
  return String.fromCodePoint(
    ...countryCode
      .toUpperCase()
      .split('')
      .map((char) => 127397 + char.charCodeAt(0)),
  )
}

export const IpInfoCard = () => {
  const { t } = useTranslation()
  const [showIp, setShowIp] = useState(false)
  const [autoRefresh, setAutoRefresh] = useLocalStorage(
    'ip-info-auto-refresh',
    true,
  )
  const [hasIntersected, setHasIntersected] = useState(false)
  const lastProbeResultRef = useRef<{ ip: string } | null>(null)
  const activeProbeRef = useRef<AbortController | null>(null)
  const detailsRequestRef = useRef<IpDetailsRequest | null>(null)
  const [details, setDetails] =
    useState<Awaited<ReturnType<typeof getPublicIpDetails>>>(null)

  const {
    data: ip,
    error,
    isLoading,
    refetch,
  } = useQuery({
    queryKey: ['home-public-ip'],
    queryFn: async () => {
      activeProbeRef.current?.abort()
      const controller = new AbortController()
      activeProbeRef.current = controller
      try {
        const nextIp = await probePublicIp(
          lastProbeResultRef.current?.ip ?? null,
          controller.signal,
        )
        if (controller.signal.aborted) throw controller.signal.reason
        lastProbeResultRef.current = nextIp ? { ip: nextIp } : null
        if (!nextIp) throw new Error('Public IP probe failed')
        return nextIp
      } finally {
        if (activeProbeRef.current === controller) activeProbeRef.current = null
      }
    },
    staleTime: 0,
    retry: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  })

  const ipInfo = ip && details?.ip === ip ? details : null

  const loadIpDetails = useCallback((address: string, force = false) => {
    const previous = detailsRequestRef.current
    if (!force && previous?.ip === address) return previous.result
    previous?.controller.abort()
    const controller = new AbortController()
    const result = getPublicIpDetails(address, controller.signal).then(
      (data) => {
        if (controller.signal.aborted) return null
        if (data) setDetails(data)
        return data
      },
    )
    detailsRequestRef.current = { ip: address, controller, result }
    return result
  }, [])

  const refresh = useAnimatedRefresh(async () => {
    const previous = lastProbeResultRef.current
    const { data: refreshedIp } = await refetch()
    const verified = lastProbeResultRef.current
    // SWR can return cached data after a failed revalidation.
    if (!refreshedIp || verified === previous || verified?.ip !== refreshedIp) {
      throw new Error('Public IP probe failed')
    }
    if (!(await loadIpDetails(refreshedIp, refreshedIp === ip))) {
      throw new Error('Public IP details refresh failed')
    }
  })
  const isManuallyRefreshing = refresh.phase === 'refreshing'

  useEffect(
    () => () => {
      activeProbeRef.current?.abort()
      detailsRequestRef.current?.controller.abort()
      detailsRequestRef.current = null
    },
    [],
  )

  const containerRef = useCallback((element: HTMLElement | null) => {
    if (!element) return
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) {
        setHasIntersected(true)
        observer.disconnect()
      }
    })
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

  const pollIp = useEffectEvent(() => {
    if (!document.hidden && !isManuallyRefreshing && !activeProbeRef.current) {
      void refetch()
    }
  })
  useEffect(() => {
    if (!autoRefresh || !hasIntersected) return
    const timer = window.setInterval(pollIp, IP_REFRESH_INTERVAL)
    return () => window.clearInterval(timer)
  }, [autoRefresh, hasIntersected])

  useEffect(() => {
    if (ip) void loadIpDetails(ip)
  }, [ip, loadIpDetails])

  let content: React.ReactNode
  if (!ip && (isLoading || isManuallyRefreshing)) {
    content = (
      <Box sx={{ display: 'flex', flexDirection: 'column', gap: 1 }}>
        <Skeleton variant="text" width="60%" height={30} />
        <Skeleton variant="text" width="80%" height={24} />
        <Skeleton variant="text" width="50%" height={24} />
      </Box>
    )
  } else if (!ip) {
    content = (
      <Box
        sx={{
          flex: 1,
          display: 'grid',
          placeItems: 'center',
          color: 'error.main',
        }}
      >
        <Typography variant="body2">
          {t('home.components.ipInfo.errors.load')}
        </Typography>
        <Button
          onClick={() => void refresh.run()}
          disabled={refresh.phase !== 'idle'}
        >
          {t('shared.actions.retry')}
        </Button>
      </Box>
    )
  } else {
    content = (
      <Box sx={{ display: 'flex', flex: 1, gap: 1.5 }}>
        <Box sx={{ width: '40%', minWidth: 0 }}>
          <Box sx={{ display: 'flex', alignItems: 'center', gap: 1, mb: 1 }}>
            <Box
              component="span"
              sx={{
                fontSize: '1.5rem',
                fontFamily: isWindows
                  ? '"twemoji mozilla", sans-serif'
                  : undefined,
              }}
            >
              {getCountryFlag(ipInfo?.country_code)}
            </Box>
            <Typography
              variant="subtitle1"
              sx={{ fontWeight: 'medium' }}
              noWrap
            >
              {ipInfo?.country || t('home.components.ipInfo.labels.unknown')}
            </Typography>
          </Box>

          <Box sx={{ display: 'flex', alignItems: 'center', mb: 1 }}>
            <Typography
              variant="body2"
              color="text.secondary"
              sx={{ flexShrink: 0 }}
            >
              {t('home.components.ipInfo.labels.ip')}:
            </Typography>
            <Typography
              variant="body2"
              sx={{
                ml: 0.5,
                minWidth: 0,
                fontSize: '0.75rem',
                fontFamily: 'monospace',
                overflowWrap: 'anywhere',
              }}
            >
              {showIp ? ip : '••••••••••'}
            </Typography>
            <IconButton
              size="small"
              aria-pressed={showIp}
              aria-label={t('home.components.ipInfo.labels.ip')}
              onClick={() => setShowIp((value) => !value)}
            >
              {showIp ? (
                <VisibilityOffOutlined fontSize="small" />
              ) : (
                <VisibilityOutlined fontSize="small" />
              )}
            </IconButton>
          </Box>

          <InfoItem
            label={t('home.components.ipInfo.labels.asn')}
            value={ipInfo?.asn ? 'AS' + ipInfo.asn : 'N/A'}
          />
        </Box>

        <Box sx={{ flex: 1, minWidth: 0 }}>
          <InfoItem
            label={t('home.components.ipInfo.labels.isp')}
            value={ipInfo?.organization}
          />
          <InfoItem
            label={t('home.components.ipInfo.labels.org')}
            value={ipInfo?.asn_organization}
          />
          <InfoItem
            label={t('home.components.ipInfo.labels.location')}
            value={[ipInfo?.city, ipInfo?.region].filter(Boolean).join(', ')}
          />
          <InfoItem
            label={t('home.components.ipInfo.labels.timezone')}
            value={ipInfo?.timezone}
          />
        </Box>
      </Box>
    )
  }

  return (
    <EnhancedCard
      title={t('home.components.ipInfo.title')}
      icon={<LocationOnOutlined />}
      iconColor="info"
      ref={containerRef}
      action={
        <AnimatedRefreshButton
          label={t('shared.actions.refresh')}
          refresh={refresh}
        />
      }
    >
      {content}
      <Box
        sx={{
          mt: 'auto',
          pt: 0.5,
          borderTop: 1,
          borderColor: 'divider',
          display: 'flex',
          justifyContent: 'space-between',
          alignItems: 'center',
          opacity: 0.7,
        }}
      >
        <FormControlLabel
          sx={{ m: 0 }}
          control={
            <Switch
              size="small"
              checked={autoRefresh}
              onChange={(_, checked) => setAutoRefresh(checked)}
            />
          }
          label={
            <Typography variant="caption">
              {t('home.components.ipInfo.labels.autoRefresh')}
              {autoRefresh && ' · 2s'}
            </Typography>
          }
        />
        {ip && error && !isManuallyRefreshing ? (
          <Typography
            variant="caption"
            color="warning.main"
            sx={{ textAlign: 'right' }}
          >
            {t('home.components.ipInfo.labels.stale')}
          </Typography>
        ) : ipInfo ? (
          <Typography variant="caption" noWrap>
            {[
              ipInfo.country_code,
              ipInfo.longitude.toFixed(2),
              ipInfo.latitude.toFixed(2),
            ]
              .filter(Boolean)
              .join(', ')}
          </Typography>
        ) : null}
      </Box>
    </EnhancedCard>
  )
}
