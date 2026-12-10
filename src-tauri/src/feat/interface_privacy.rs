use crate::{
    config::{Config, interface_privacy as state},
    core::{claude_guard, tray::Tray},
    utils::window_manager::WindowManager,
};
use anyhow::{Context as _, Result};
use clash_verge_logging::{Type, logging, logging_error};
use tokio::sync::Mutex;

mod administrator;
mod hello;

static TRANSITION: Mutex<()> = Mutex::const_new(());

pub(crate) async fn hide_interface() -> Result<()> {
    let _transition = TRANSITION.lock().await;
    if state::is_hidden() {
        return Ok(());
    }
    let _config_write = Config::lock_config_write().await;
    claude_guard::require_global_tun().await?;
    let settings = Config::verge().await.data_arc();
    anyhow::ensure!(
        settings
            .claude_guard
            .as_ref()
            .is_some_and(|guard| guard.expected_ip.is_some()),
        "{}",
        clash_verge_i18n::t!("interfacePrivacy.claudeGuardRequired")
    );
    let window = WindowManager::get_main_window().context("The main window is unavailable")?;
    state::set_hidden(true)?;

    let result = async {
        Tray::global().set_interface_visible(false).await?;
        window.destroy()?;
        Ok(())
    }
    .await;
    if let Err(error) = result {
        state::set_hidden(false).context("Failed to restore the interface setting")?;
        logging_error!(Type::Tray, Tray::global().set_interface_visible(true).await);
        return Err(error);
    }
    Ok(())
}

pub(crate) async fn restore_interface_if_hidden() -> Result<bool> {
    if !state::is_hidden() {
        return Ok(true);
    }
    let Ok(_transition) = TRANSITION.try_lock() else {
        return Ok(false);
    };
    if !state::is_hidden() {
        return Ok(true);
    }

    let verified = match hello::confirm().await {
        Ok(Some(verified)) => verified,
        Ok(None) => tokio::task::spawn_blocking(administrator::confirm_with_password).await??,
        Err(error) => {
            logging!(
                warn,
                Type::Window,
                "Windows Hello could not start or complete: {error:#}"
            );
            tokio::task::spawn_blocking(administrator::confirm_with_password).await??
        }
    };
    if !verified {
        return Ok(false);
    }

    state::set_hidden(false)?;
    logging_error!(Type::Tray, Tray::global().set_interface_visible(true).await);
    Ok(true)
}
