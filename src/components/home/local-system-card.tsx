import { ComputerOutlined } from '@mui/icons-material'
import {
  Divider,
  MenuItem,
  Select,
  Skeleton,
  Stack,
  Typography,
} from '@mui/material'
import { useLockFn } from 'ahooks'
import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'

import {
  getLocalSystemOptions,
  getLocalSystemSettings,
  setLocalRegion,
  setLocalTimeZone,
} from '@/services/cmds'
import { mutate } from '@/services/mutate'
import { useQuery } from '@/services/query-client'

import { EnhancedCard } from './enhanced-card'

function displayName(
  value: string | null | undefined,
  type: 'language' | 'region',
  locale?: string,
) {
  if (!value) return undefined
  try {
    return new Intl.DisplayNames(locale, { type }).of(value) ?? value
  } catch {
    return value
  }
}

export const LocalSystemCard = () => {
  const { t, i18n } = useTranslation()
  const [isChanging, setIsChanging] = useState(false)
  const { data, isLoading } = useQuery({
    queryKey: ['getLocalSystemSettings'],
    queryFn: getLocalSystemSettings,
    refetchInterval: 2000,
    refetchOnWindowFocus: true,
  })
  const { data: options } = useQuery({
    queryKey: ['getLocalSystemOptions'],
    queryFn: getLocalSystemOptions,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  })
  const locale = i18n.resolvedLanguage
  const regionOptions = useMemo(
    () =>
      (options?.regions ?? [])
        .map((id) => ({ id, label: displayName(id, 'region', locale) ?? id }))
        .sort((left, right) => left.label.localeCompare(right.label, locale)),
    [options?.regions, locale],
  )
  const changeSetting = useLockFn(async (apply: () => Promise<void>) => {
    setIsChanging(true)
    try {
      await mutate(apply, {
        id: 'set-local-system-setting',
        revalidate: [['getLocalSystemSettings']],
      })
    } catch {
      // The intent funnel reports the Windows error.
    } finally {
      setIsChanging(false)
    }
  })

  const unknown = t('home.components.ipInfo.labels.unknown')
  const fields = [
    {
      label: t('home.components.localSystem.fields.language'),
      value: displayName(data?.language, 'language', locale),
    },
    {
      label: t('home.components.localSystem.fields.timeZone'),
      value: data?.time_zone,
      choices: options?.time_zones ?? [],
      apply: setLocalTimeZone,
    },
    {
      label: t('home.components.localSystem.fields.region'),
      value: data?.region,
      choices: regionOptions,
      apply: setLocalRegion,
    },
  ]

  return (
    <EnhancedCard
      title={t('home.components.localSystem.title')}
      icon={<ComputerOutlined />}
      iconColor="primary"
    >
      <Stack spacing={1.5} divider={<Divider />}>
        {fields.map(({ label, value, choices, apply }) => (
          <Stack
            key={label}
            direction="row"
            spacing={2}
            sx={{ justifyContent: 'space-between', alignItems: 'center' }}
          >
            <Typography
              variant="body2"
              color="text.secondary"
              sx={{ flexShrink: 0 }}
            >
              {label}
            </Typography>
            {isLoading ? (
              <Skeleton width={116} />
            ) : apply && choices ? (
              <Select
                size="small"
                inputProps={{ 'aria-label': label }}
                displayEmpty
                value={
                  choices.some((option) => option.id === value)
                    ? (value ?? '')
                    : ''
                }
                renderValue={(selected) =>
                  choices.find((option) => option.id === selected)?.label ??
                  value ??
                  unknown
                }
                onChange={({ target: { value } }) =>
                  void changeSetting(() => apply(value))
                }
                disabled={isChanging || choices.length === 0}
                MenuProps={{ slotProps: { paper: { sx: { maxHeight: 320 } } } }}
                sx={{
                  width: '64%',
                  maxWidth: 300,
                  minWidth: 0,
                  fontSize: '0.875rem',
                }}
              >
                {choices.map(({ id, label }) => (
                  <MenuItem key={id} value={id}>
                    {label}
                  </MenuItem>
                ))}
              </Select>
            ) : (
              <Typography
                variant="body2"
                sx={{
                  fontWeight: 'medium',
                  textAlign: 'right',
                  overflowWrap: 'anywhere',
                }}
              >
                {value || unknown}
              </Typography>
            )}
          </Stack>
        ))}
      </Stack>
    </EnhancedCard>
  )
}
