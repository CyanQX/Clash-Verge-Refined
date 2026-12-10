use std::{io, mem, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::{ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_NOT_ACTIVE},
    System::Services::{
        CloseServiceHandle, ControlService, OpenSCManagerW, OpenServiceW, QUERY_SERVICE_CONFIGW, QueryServiceConfigW,
        QueryServiceStatus, SC_HANDLE, SC_MANAGER_CONNECT, SERVICE_CONTROL_STOP, SERVICE_QUERY_CONFIG,
        SERVICE_QUERY_STATUS, SERVICE_STATUS, SERVICE_STOP, SERVICE_STOP_PENDING, SERVICE_STOPPED,
    },
};

struct ServiceHandle(SC_HANDLE);

impl Drop for ServiceHandle {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

pub(super) fn stop() -> io::Result<()> {
    let manager = unsafe { OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT) };
    if manager.is_null() {
        return Err(io::Error::last_os_error());
    }
    let manager = ServiceHandle(manager);
    let name = windows_sys::core::w!("CoworkVMService");
    let service = unsafe {
        OpenServiceW(
            manager.0,
            name,
            SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS | SERVICE_STOP,
        )
    };
    if service.is_null() {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST as i32) {
            Ok(())
        } else {
            Err(error)
        };
    }
    let service = ServiceHandle(service);
    let mut status = SERVICE_STATUS::default();
    if unsafe { QueryServiceStatus(service.0, &mut status) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if matches!(status.dwCurrentState, SERVICE_STOPPED | SERVICE_STOP_PENDING) {
        return Ok(());
    }
    if !is_claude_command(&binary_command(&service)?) {
        return Err(io::Error::other(
            "CoworkVMService is not registered to the Claude package",
        ));
    }
    if unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_SERVICE_NOT_ACTIVE as i32) {
            return Err(error);
        }
    }
    Ok(())
}

fn binary_command(service: &ServiceHandle) -> io::Result<String> {
    let mut bytes = 0;
    unsafe { QueryServiceConfigW(service.0, ptr::null_mut(), 0, &mut bytes) };
    if bytes == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut config =
        vec![QUERY_SERVICE_CONFIGW::default(); (bytes as usize).div_ceil(mem::size_of::<QUERY_SERVICE_CONFIGW>())];
    let capacity = bytes;
    if unsafe { QueryServiceConfigW(service.0, config.as_mut_ptr(), bytes, &mut bytes) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let path = config[0].lpBinaryPathName;
    let start = config.as_ptr().addr();
    if path.addr() < start || path.addr() >= start + capacity as usize {
        return Err(io::Error::other("The service has no binary path"));
    }
    let max_length = (start + capacity as usize - path.addr()) / 2;
    let length = (0..max_length)
        .find(|index| unsafe { *path.add(*index) == 0 })
        .ok_or_else(|| io::Error::other("The service binary path is incomplete"))?;
    Ok(String::from_utf16_lossy(unsafe {
        std::slice::from_raw_parts(path, length)
    }))
}

fn is_claude_command(command: &str) -> bool {
    let command = command.trim();
    let executable = command
        .strip_prefix('"')
        .and_then(|rest| rest.split_once('"').map(|(path, _)| path))
        .unwrap_or(command);
    let mut parts = Path::new(executable).iter().rev();
    for name in ["cowork-svc.exe", "resources", "app"] {
        if !parts.next().is_some_and(|part| part.eq_ignore_ascii_case(name)) {
            return false;
        }
    }
    parts.next().is_some_and(|package| {
        let package = package.as_encoded_bytes();
        let package = package.to_ascii_lowercase();
        package.starts_with(b"claude_") && package.ends_with(b"_pzs8sxrjxfjjc")
    }) && parts
        .next()
        .is_some_and(|parent| parent.eq_ignore_ascii_case("WindowsApps"))
}

#[cfg(test)]
mod tests {
    use super::is_claude_command;

    #[test]
    fn stops_only_the_claude_package_service() {
        assert!(is_claude_command(
            r#""C:\Program Files\WindowsApps\Claude_18.57950.2.0_x64__pzs8sxrjxfjjc\app\resources\cowork-svc.exe""#
        ));
        assert!(!is_claude_command(
            r#""C:\Program Files\WindowsApps\Claude_18.57950.2.0_x64__other\app\resources\cowork-svc.exe""#
        ));
        assert!(!is_claude_command(r"C:\Other\app\resources\cowork-svc.exe"));
    }
}
