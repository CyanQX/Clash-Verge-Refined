use crate::config::{Config, IVerge};
use anyhow::Result;
use clash_verge_draft::SharedDraft;
use serde_yaml_ng::Mapping;
use tokio::sync::MutexGuard;

pub async fn patch_clash(patch: &Mapping) -> Result<()> {
    let config_write = Config::try_lock_config_write()?;
    apply_clash_patch_locked(&config_write, patch).await
}

pub(super) async fn apply_clash_patch_locked(config_write: &MutexGuard<'_, ()>, patch: &Mapping) -> Result<()> {
    super::executor::apply(
        config_write,
        super::executor::Patch::Clash(patch),
        super::effects::clash_effects(patch),
    )
    .await
}

#[cfg(windows)]
pub(crate) async fn set_claude_guard(enabled: bool) -> Result<()> {
    let baseline = if enabled {
        crate::core::claude_guard::capture_baseline().await?
    } else {
        crate::config::ClaudeGuardConfig {
            expected_ip: None,
            expected_time_zone: None,
        }
    };
    let patch = IVerge {
        claude_guard: Some(baseline),
        ..IVerge::default()
    };
    patch_verge(&patch, false).await
}

/// Apply a patch, then reconcile TUN when its setting changes.
///
/// TUN patches do not always produce a Run State transition, so reconciliation is explicit.
pub async fn patch_verge(patch: &IVerge, not_save_file: bool) -> Result<()> {
    apply_verge_patch(patch, not_save_file).await?;
    if patch.enable_tun_mode.is_some() {
        super::reconcile_tun_availability().await;
    }
    Ok(())
}

/// Apply a patch without post-update reconciliation.
pub(super) async fn apply_verge_patch(patch: &IVerge, not_save_file: bool) -> Result<()> {
    let config_write = Config::lock_config_write().await;
    apply_verge_patch_locked(&config_write, patch, not_save_file).await
}

/// Apply a patch with the shared configuration write lock already held.
/// Callers must pass the guard returned by [`Config::lock_config_write`].
pub(super) async fn apply_verge_patch_locked(
    config_write: &MutexGuard<'_, ()>,
    patch: &IVerge,
    not_save_file: bool,
) -> Result<()> {
    #[cfg(windows)]
    if patch
        .claude_guard
        .as_ref()
        .is_some_and(|guard| guard.expected_ip.is_some())
    {
        anyhow::ensure!(
            patch.enable_tun_mode != Some(false),
            "{}",
            clash_verge_i18n::t!("claudeGuard.globalTunRequired")
        );
        crate::core::claude_guard::require_global_tun().await?;
    }
    super::executor::apply(
        config_write,
        super::executor::Patch::Verge {
            patch,
            persist: !not_save_file,
        },
        super::effects::verge_effects(patch),
    )
    .await
}

pub async fn fetch_verge_config() -> Result<SharedDraft<IVerge>> {
    let draft = Config::verge().await;
    let data = draft.data_arc();
    Ok(data)
}
