import { Box } from '@mui/material'
import { useTranslation } from 'react-i18next'

import { Switch, TooltipIcon, switchChangeValue } from '@/components/base'
import ProxyControlSwitches from '@/components/shared/proxy-control-switches'
import { useVerge } from '@/hooks/use-verge'
import { hideInterface, setClaudeGuard } from '@/services/cmds'
import { mutate } from '@/services/mutate'
import getSystem from '@/utils/get-system'

import { GuardState } from './mods/guard-state'
import { SettingList, SettingItem } from './mods/setting-comp'

interface Props {
  onError?: (err: Error) => void
}

const isWindows = getSystem() === 'windows'

const SettingSystem = ({ onError }: Props) => {
  const { t } = useTranslation()

  const { verge, mutateVerge, patchVerge } = useVerge()

  const { claude_guard, enable_auto_launch, enable_silent_start } = verge ?? {}

  const onChangeData = (patch: Partial<IVergeConfig>) => {
    mutateVerge((prev) => ({ ...prev, ...patch }))
  }

  return (
    <SettingList title={t('settings.sections.system.title')}>
      <Box data-setting-target="settings.sections.system.toggles.tunMode">
        <ProxyControlSwitches
          label={t('settings.sections.system.toggles.tunMode')}
          onError={onError}
        />
      </Box>

      <Box data-setting-target="settings.sections.system.toggles.systemProxy">
        <ProxyControlSwitches
          label={t('settings.sections.system.toggles.systemProxy')}
          onError={onError}
        />
      </Box>

      {isWindows && (
        <SettingItem
          data-setting-target="settings.sections.system.fields.claudeGuard"
          label={t('settings.sections.system.fields.claudeGuard')}
          extra={
            <TooltipIcon
              title={t('settings.sections.system.tooltips.claudeGuard')}
              sx={{ opacity: '0.7' }}
            />
          }
        >
          <GuardState
            value={Boolean(claude_guard?.expected_ip)}
            valueProps="checked"
            onCatch={onError}
            onFormat={switchChangeValue}
            onGuard={async (enabled) => {
              await mutate(() => setClaudeGuard(enabled), {
                id: 'patch-verge-config',
                revalidate: [['getVergeConfig']],
                errorNotice: false,
              })
            }}
          >
            <Switch edge="end" />
          </GuardState>
        </SettingItem>
      )}

      <SettingItem
        data-setting-target="settings.sections.system.fields.autoLaunch"
        label={t('settings.sections.system.fields.autoLaunch')}
      >
        <GuardState
          value={enable_auto_launch ?? false}
          valueProps="checked"
          onCatch={onError}
          onFormat={switchChangeValue}
          onChange={(e) => {
            onChangeData({ enable_auto_launch: e })
          }}
          onGuard={async (e) => {
            try {
              await patchVerge({ enable_auto_launch: e })
              return Promise.resolve()
            } catch (error) {
              // 如果出错，恢复原始状态
              onChangeData({ enable_auto_launch: !e })
              return Promise.reject(error)
            }
          }}
        >
          <Switch edge="end" />
        </GuardState>
      </SettingItem>

      <SettingItem
        data-setting-target="settings.sections.system.fields.silentStart"
        label={t('settings.sections.system.fields.silentStart')}
        extra={
          <TooltipIcon
            title={t('settings.sections.system.tooltips.silentStart')}
            sx={{ opacity: '0.7' }}
          />
        }
      >
        <GuardState
          value={enable_silent_start ?? false}
          valueProps="checked"
          onCatch={onError}
          onFormat={switchChangeValue}
          onChange={(e) => onChangeData({ enable_silent_start: e })}
          onGuard={(e) => patchVerge({ enable_silent_start: e })}
        >
          <Switch edge="end" />
        </GuardState>
      </SettingItem>

      {isWindows && (
        <SettingItem
          data-setting-target="settings.sections.system.fields.hideInterface"
          label={t('settings.sections.system.fields.hideInterface')}
          extra={
            <TooltipIcon
              title={t('settings.sections.system.tooltips.hideInterface')}
              sx={{ opacity: '0.7' }}
            />
          }
        >
          <GuardState
            value={false}
            valueProps="checked"
            onCatch={onError}
            onFormat={switchChangeValue}
            onGuard={async () => {
              await mutate(hideInterface, {
                id: 'hide-interface',
                errorNotice: false,
              })
            }}
          >
            <Switch
              edge="end"
              slotProps={{
                input: {
                  'aria-label': t(
                    'settings.sections.system.fields.hideInterface',
                  ),
                },
              }}
            />
          </GuardState>
        </SettingItem>
      )}
    </SettingList>
  )
}

export default SettingSystem
