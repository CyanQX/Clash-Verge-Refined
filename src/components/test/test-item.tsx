import { Box, Button, Divider, styled } from '@mui/material'
import { useLockFn } from 'ahooks'
import { useEffect, useEffectEvent, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { BaseLoading } from '@/components/base'
import { cmdTestDelay } from '@/services/cmds'
import delayManager from '@/services/delay'
import { showNotice } from '@/services/notice-service'
import { useTestAllCounter } from '@/store/app-store-context'

import { TestBox } from './test-box'

interface Props {
  name: string
  url: string
  icon: string
}

export const TestItem = ({ name, url, icon }: Props) => {
  const { t } = useTranslation()
  const [delay, setDelay] = useState(-1)

  const onDelay = useLockFn(async () => {
    setDelay(-2)
    try {
      setDelay(await cmdTestDelay(url))
    } catch (error) {
      setDelay(-1)
      showNotice.error(error)
    }
  })

  const testAllCounter = useTestAllCounter()
  const lastTestAllCounterRef = useRef(testAllCounter)
  const onTestAll = useEffectEvent(() => {
    void onDelay()
  })

  useEffect(() => {
    if (lastTestAllCounterRef.current !== testAllCounter) {
      lastTestAllCounterRef.current = testAllCounter
      onTestAll()
    }
  }, [testAllCounter])

  const testLabel = t('tests.components.item.actions.test')

  return (
    <TestBox sx={{ px: 1, textAlign: 'center' }}>
      <Box
        component="img"
        src={icon}
        alt=""
        sx={{ display: 'block', mx: 'auto', width: 40, height: 40 }}
      />
      <Box>{name}</Box>
      <Divider sx={{ mt: 1 }} />
      <TestButton
        size="small"
        aria-label={testLabel + ' ' + name}
        disabled={delay === -2}
        onClick={() => void onDelay()}
        sx={{
          mt: 1,
          color: delay >= 0 ? delayManager.formatDelayColor(delay) : undefined,
        }}
      >
        {delay === -2 ? (
          <BaseLoading />
        ) : delay >= 0 ? (
          delayManager.formatDelay(delay)
        ) : (
          testLabel
        )}
      </TestButton>
    </TestBox>
  )
}

const TestButton = styled(Button)({
  minWidth: 0,
  padding: '3px 6px',
  fontSize: 14,
  textTransform: 'none',
})
