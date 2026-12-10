import { NetworkCheck } from '@mui/icons-material'
import { Box, IconButton, Tooltip } from '@mui/material'
import { useTranslation } from 'react-i18next'

import claude from '@/assets/image/test/claude.svg'
import github from '@/assets/image/test/github.svg'
import google from '@/assets/image/test/google.svg'
import gpt from '@/assets/image/test/gpt.svg'
import { TestItem } from '@/components/test/test-item'
import { emitTestAll } from '@/services/bus'

import { EnhancedCard } from './enhanced-card'

const WEBSITE_TESTS = [
  { name: 'GitHub', url: 'https://github.com', icon: github },
  { name: 'Google', url: 'https://www.google.com', icon: google },
  { name: 'Claude', url: 'https://claude.ai', icon: claude },
  { name: 'GPT', url: 'https://chatgpt.com', icon: gpt },
]

export const TestCard = () => {
  const { t } = useTranslation()
  const testAllLabel = t('tests.page.actions.testAll')

  return (
    <EnhancedCard
      title={t('home.components.tests.title')}
      icon={<NetworkCheck />}
      action={
        <Tooltip title={testAllLabel} arrow>
          <IconButton
            size="small"
            aria-label={testAllLabel}
            onClick={() => emitTestAll()}
          >
            <NetworkCheck fontSize="small" />
          </IconButton>
        </Tooltip>
      }
    >
      <Box
        sx={{
          display: 'grid',
          gridTemplateColumns: 'repeat(auto-fit, minmax(80px, 1fr))',
          gap: 1,
        }}
      >
        {WEBSITE_TESTS.map((site) => (
          <TestItem key={site.name} {...site} />
        ))}
      </Box>
    </EnhancedCard>
  )
}
