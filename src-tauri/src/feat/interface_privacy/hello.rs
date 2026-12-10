use super::administrator;
use crate::core::handle::Handle;
use anyhow::{Context as _, Result};
use std::io;
use std::ptr::{null, null_mut};
use tauri::AppHandle;
use tokio::sync::oneshot;
use windows::{
    Foundation::IAsyncOperation,
    Security::Credentials::UI::{UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability},
    Win32::{Foundation::HWND, System::WinRT::IUserConsentVerifierInterop},
    core::{HSTRING, factory, w},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_EX_TOOLWINDOW, WS_POPUP};

struct PromptOwner {
    app: AppHandle,
    hwnd: isize,
}

impl Drop for PromptOwner {
    fn drop(&mut self) {
        let hwnd = self.hwnd;
        let _ = self.app.run_on_main_thread(move || {
            // SAFETY: DestroyWindow runs on the same thread that created this window.
            unsafe { DestroyWindow(hwnd as _) };
        });
    }
}

pub(super) async fn confirm() -> Result<Option<bool>> {
    if !administrator::interactive_user_is_administrator()?
        || UserConsentVerifier::CheckAvailabilityAsync()?.await? != UserConsentVerifierAvailability::Available
    {
        return Ok(None);
    }

    let app = Handle::app_handle();
    let owner_app = app.clone();
    let (sender, receiver) = oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = sender.send(start_prompt(owner_app));
    })?;
    let (_owner, prompt) = receiver.await.context("Windows Hello did not start")??;
    Ok(match prompt.await? {
        UserConsentVerificationResult::Verified => Some(administrator::interactive_user_is_administrator()?),
        UserConsentVerificationResult::Canceled | UserConsentVerificationResult::RetriesExhausted => Some(false),
        _ => None,
    })
}

fn start_prompt(app: AppHandle) -> Result<(PromptOwner, IAsyncOperation<UserConsentVerificationResult>)> {
    let service = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
    // Windows Hello needs a native owner even when the Clash Verge window has been destroyed.
    // SAFETY: STATIC is a system window class, and this call runs on the app's GUI thread.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC").as_ptr(),
            w!("Clash Verge").as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    };
    if hwnd.is_null() {
        return Err(io::Error::last_os_error()).context("Failed to create a Windows Hello owner window");
    }
    let owner = PromptOwner {
        app,
        hwnd: hwnd as isize,
    };
    let message = HSTRING::from(clash_verge_i18n::t!("interfacePrivacy.hello").as_ref());
    // SAFETY: The HWND belongs to this process and its guard keeps it alive through verification.
    let prompt = unsafe { service.RequestVerificationForWindowAsync(HWND(hwnd), &message) }?;
    Ok((owner, prompt))
}
