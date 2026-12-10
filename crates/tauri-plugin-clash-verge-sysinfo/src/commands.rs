use parking_lot::RwLock;
use serde::Serialize;
use tauri::{AppHandle, Runtime, State, command};
use tauri_plugin_clipboard_manager::ClipboardExt as _;

use crate::Platform;

#[derive(Serialize, specta::Type)]
pub struct SystemInfo {
    pub system_name: String,
    pub system_version: String,
}

impl From<&Platform> for SystemInfo {
    fn from(platform: &Platform) -> Self {
        Self {
            system_name: platform.sysinfo.system_name.clone(),
            system_version: platform.sysinfo.system_version.clone(),
        }
    }
}

#[command]
#[specta::specta]
pub fn get_system_info(state: State<'_, RwLock<Platform>>) -> Result<SystemInfo, String> {
    let platform = state.inner().read();
    Ok(SystemInfo::from(&*platform))
}

#[derive(Default, Serialize, specta::Type)]
pub struct LocalSystemSettings {
    pub language: Option<String>,
    pub time_zone: Option<String>,
    pub region: Option<String>,
}

#[derive(Serialize, specta::Type)]
pub struct LocalTimeZoneOption {
    pub id: String,
    pub label: String,
}

#[derive(Serialize, specta::Type)]
pub struct LocalSystemOptions {
    pub time_zones: Vec<LocalTimeZoneOption>,
    pub regions: Vec<String>,
}

#[command]
#[specta::specta]
pub fn get_local_system_settings() -> LocalSystemSettings {
    #[cfg(windows)]
    {
        crate::local_settings::read()
    }
    #[cfg(not(windows))]
    {
        LocalSystemSettings::default()
    }
}

#[command]
#[specta::specta]
pub fn get_local_system_options() -> Result<LocalSystemOptions, String> {
    #[cfg(windows)]
    {
        crate::local_settings::options().map_err(|error| error.to_string())
    }
    #[cfg(not(windows))]
    {
        Err("Local system options are available on Windows".into())
    }
}

#[command]
#[specta::specta]
pub async fn set_local_time_zone(time_zone: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        tauri::async_runtime::spawn_blocking(move || crate::local_settings::set_time_zone(&time_zone))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = time_zone;
        Err("Changing the time zone is available on Windows".into())
    }
}

#[command]
#[specta::specta]
pub fn set_local_region(region: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        crate::local_settings::set_region(&region).map_err(|error| error.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = region;
        Err("Changing the region is available on Windows".into())
    }
}

/// 获取应用的运行时间（毫秒）
#[command]
#[specta::specta]
pub fn get_app_uptime(state: State<'_, RwLock<Platform>>) -> Result<u128, String> {
    Ok(state.inner().read().appinfo.app_startup_time.elapsed().as_millis())
}

#[command]
#[specta::specta]
pub fn export_diagnostic_info<R: Runtime>(
    app_handle: AppHandle<R>,
    state: State<'_, RwLock<Platform>>,
) -> Result<(), String> {
    let info = state.inner().read().to_string();
    let clipboard = app_handle.clipboard();
    clipboard.write_text(info).map_err(|error| error.to_string())
}
