use anyhow::{Context as _, Result, ensure};
use clash_verge_logging::{Type, logging};
use std::io;
use std::mem::{offset_of, size_of};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_CANCELLED, ERROR_SUCCESS, HANDLE};
use windows_sys::Win32::Security::{
    Credentials::{
        CRED_MAX_CREDENTIAL_BLOB_SIZE, CREDUI_FLAGS_ALWAYS_SHOW_UI, CREDUI_FLAGS_DO_NOT_PERSIST,
        CREDUI_FLAGS_EXCLUDE_CERTIFICATES, CREDUI_FLAGS_GENERIC_CREDENTIALS, CREDUI_INFOW, CREDUI_MAX_USERNAME_LENGTH,
        CredUIPromptForCredentialsW,
    },
    EqualSid, GetTokenInformation, IsWellKnownSid, LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, LogonUserW,
    SID_AND_ATTRIBUTES, TOKEN_GROUPS, TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TOKEN_USER, TokenGroups, TokenUser,
    WinBuiltinAdministratorsSid,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

const USER_CAPACITY: usize = CREDUI_MAX_USERNAME_LENGTH as usize + 1;
const PASSWORD_CAPACITY: usize = CRED_MAX_CREDENTIAL_BLOB_SIZE as usize / size_of::<u16>() + 1;
struct Password([u16; PASSWORD_CAPACITY]);

impl Drop for Password {
    fn drop(&mut self) {
        for value in &mut self.0 {
            // SAFETY: Volatile writes keep the compiler from discarding the erase.
            unsafe { std::ptr::write_volatile(value, 0) };
        }
    }
}

pub(super) fn confirm_with_password() -> Result<bool> {
    let caption: Vec<u16> = "Clash Verge".encode_utf16().chain([0]).collect();
    let message: Vec<u16> = clash_verge_i18n::t!("interfacePrivacy.verification")
        .encode_utf16()
        .chain([0])
        .collect();
    let info = CREDUI_INFOW {
        cbSize: size_of::<CREDUI_INFOW>() as u32,
        pszCaptionText: caption.as_ptr(),
        pszMessageText: message.as_ptr(),
        ..Default::default()
    };
    let mut auth_error = ERROR_SUCCESS;
    loop {
        let mut user = [0; USER_CAPACITY];
        let mut password = Password([0; PASSWORD_CAPACITY]);
        // SAFETY: CredUI receives writable NUL-terminated buffers and their lengths.
        let status = unsafe {
            CredUIPromptForCredentialsW(
                &info,
                caption.as_ptr(),
                null(),
                auth_error,
                user.as_mut_ptr(),
                USER_CAPACITY as u32,
                password.0.as_mut_ptr(),
                PASSWORD_CAPACITY as u32,
                null_mut(),
                CREDUI_FLAGS_GENERIC_CREDENTIALS
                    | CREDUI_FLAGS_ALWAYS_SHOW_UI
                    | CREDUI_FLAGS_DO_NOT_PERSIST
                    | CREDUI_FLAGS_EXCLUDE_CERTIFICATES,
            )
        };
        match status {
            ERROR_CANCELLED => return Ok(false),
            ERROR_SUCCESS => {}
            error => {
                return Err(io::Error::from_raw_os_error(error as i32)).context("Windows credential prompt failed");
            }
        }
        let login = log_on(&mut user, &password);
        drop(password);
        match login {
            Ok(token) if administrator_group(&token)? => return Ok(true),
            Ok(_) => {
                logging!(
                    warn,
                    Type::Window,
                    "Windows login succeeded without administrator membership"
                );
                auth_error = ERROR_ACCESS_DENIED;
            }
            Err(error) => {
                auth_error = error.raw_os_error().unwrap_or(ERROR_ACCESS_DENIED as i32) as u32;
                logging!(
                    warn,
                    Type::Window,
                    "Windows administrator login failed (error {auth_error})"
                );
            }
        }
    }
}

fn log_on(user: &mut [u16; USER_CAPACITY], password: &Password) -> io::Result<OwnedHandle> {
    let local_domain = [u16::from(b'.'), 0];
    let (user, domain) = if let Some(separator) = user
        .iter()
        .take_while(|&&ch| ch != 0)
        .position(|&ch| ch == u16::from(b'\\'))
    {
        user[separator] = 0;
        (user[separator + 1..].as_ptr(), user.as_ptr())
    } else if user.contains(&u16::from(b'@')) {
        (user.as_ptr(), null())
    } else {
        (user.as_ptr(), local_domain.as_ptr())
    };
    let mut token: HANDLE = null_mut();
    // SAFETY: CredUI filled the NUL-terminated inputs and Windows writes the token handle.
    if unsafe {
        LogonUserW(
            user,
            domain,
            password.0.as_ptr(),
            LOGON32_LOGON_INTERACTIVE,
            LOGON32_PROVIDER_DEFAULT,
            &mut token,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful LogonUserW transfers ownership of the handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(token) })
}

pub(super) fn interactive_user_is_administrator() -> Result<bool> {
    let mut pid = 0;
    // SAFETY: The shell window may be absent. GetWindowThreadProcessId leaves pid zero in that case.
    unsafe { GetWindowThreadProcessId(GetShellWindow(), &mut pid) };
    if pid == 0 {
        return Ok(false);
    }
    // SAFETY: The non-inheritable handle has only the rights needed to query the shell token.
    let shell = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    ensure!(!shell.is_null(), io::Error::last_os_error());
    // SAFETY: OpenProcess transfers ownership of a non-null handle.
    let shell = unsafe { OwnedHandle::from_raw_handle(shell) };
    // SAFETY: The current-process pseudo handle is valid for token queries.
    let current = process_token(unsafe { GetCurrentProcess() })?;
    let shell = process_token(shell.as_raw_handle())?;
    let (current_user, current_len) = token_information(&current, TokenUser)?;
    let (shell_user, shell_len) = token_information(&shell, TokenUser)?;
    ensure!(
        current_len >= size_of::<TOKEN_USER>() && shell_len >= size_of::<TOKEN_USER>(),
        "Invalid Windows token user"
    );
    // SAFETY: Both aligned buffers contain a TOKEN_USER with a SID valid while the buffer is alive.
    let same_user = unsafe {
        EqualSid(
            (*current_user.as_ptr().cast::<TOKEN_USER>()).User.Sid,
            (*shell_user.as_ptr().cast::<TOKEN_USER>()).User.Sid,
        )
    } != 0;
    // Windows Hello verifies the interactive user, which may differ from the application's account.
    Ok(same_user && administrator_group(&current)?)
}

fn process_token(process: HANDLE) -> io::Result<OwnedHandle> {
    let mut token = null_mut();
    // SAFETY: The process handle lives through the call. Windows writes the query-only token.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Successful OpenProcessToken transfers ownership of the handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(token) })
}

fn token_information(token: &OwnedHandle, class: TOKEN_INFORMATION_CLASS) -> io::Result<(Vec<usize>, usize)> {
    let mut len = 0;
    let handle = token.as_raw_handle();
    // SAFETY: A null buffer asks Windows for the required size.
    unsafe { GetTokenInformation(handle, class, null_mut(), 0, &mut len) };
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0_usize; (len as usize).div_ceil(size_of::<usize>())];
    // SAFETY: The buffer is aligned and holds at least len bytes.
    if unsafe { GetTokenInformation(handle, class, buffer.as_mut_ptr().cast(), len, &mut len) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((buffer, len as usize))
}

fn administrator_group(token: &OwnedHandle) -> Result<bool> {
    let (buffer, len) = token_information(token, TokenGroups)?;
    let group_offset = offset_of!(TOKEN_GROUPS, Groups);
    ensure!(len >= group_offset, "Invalid Windows token groups");
    // An authenticated administrator may have a filtered token with the Administrators SID marked deny-only.
    // SAFETY: The group header and array were initialized by GetTokenInformation.
    let count = unsafe { buffer.as_ptr().cast::<u32>().read() } as usize;
    ensure!(
        count <= (len - group_offset) / size_of::<SID_AND_ATTRIBUTES>(),
        "Invalid Windows token groups"
    );
    // SAFETY: The array length was checked and the backing buffer stays alive during SID inspection.
    let groups = unsafe {
        let start = buffer
            .as_ptr()
            .cast::<u8>()
            .add(group_offset)
            .cast::<SID_AND_ATTRIBUTES>();
        std::slice::from_raw_parts(start, count)
    };
    Ok(groups
        .iter()
        .any(|group| unsafe { IsWellKnownSid(group.Sid, WinBuiltinAdministratorsSid) } != 0))
}
