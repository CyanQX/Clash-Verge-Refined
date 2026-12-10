use crate::commands::{LocalSystemOptions, LocalSystemSettings, LocalTimeZoneOption};
use std::{
    ffi::OsString,
    io,
    os::windows::{ffi::OsStringExt as _, process::CommandExt as _},
    path::PathBuf,
    process::Command,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, LPARAM},
    Globalization::{
        EnumSystemGeoNames, GEOCLASS_NATION, GetUserDefaultGeoName, GetUserPreferredUILanguages, MUI_LANGUAGE_NAME,
        SetUserGeoName,
    },
    System::{
        SystemInformation::GetSystemDirectoryW,
        Threading::CREATE_NO_WINDOW,
        Time::{
            DYNAMIC_TIME_ZONE_INFORMATION, EnumDynamicTimeZoneInformation, GetDynamicTimeZoneInformation,
            TIME_ZONE_ID_INVALID,
        },
    },
};

pub fn read() -> LocalSystemSettings {
    LocalSystemSettings {
        language: user_ui_language(),
        time_zone: time_zone_name(),
        region: user_region(),
    }
}

pub(crate) fn options() -> io::Result<LocalSystemOptions> {
    let time_zones = time_zones()?
        .into_iter()
        .map(|(offset, id, name)| {
            let sign = if offset < 0 { '-' } else { '+' };
            let minutes = offset.unsigned_abs();
            let label = format!("(UTC{sign}{:02}:{:02}) {name}", minutes / 60, minutes % 60);
            LocalTimeZoneOption { id, label }
        })
        .collect();
    Ok(LocalSystemOptions {
        time_zones,
        regions: regions()?,
    })
}

pub(crate) fn set_time_zone(zone: &str) -> io::Result<()> {
    if time_zone_name().as_deref() == Some(zone) {
        return Ok(());
    }
    if !time_zones()?.iter().any(|(_, id, _)| id == zone) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Unrecognized Windows time zone",
        ));
    }
    let mut directory = [0; 260];
    let length = unsafe { GetSystemDirectoryW(directory.as_mut_ptr(), directory.len() as u32) } as usize;
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    if length >= directory.len() {
        return Err(io::Error::other("Windows system directory path is too long"));
    }
    let tzutil = PathBuf::from(OsString::from_wide(&directory[..length])).join("tzutil.exe");
    let output = Command::new(tzutil)
        .args(["/s", zone])
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Windows could not change the time zone ({})",
            output.status
        )));
    }
    if time_zone_name().as_deref() != Some(zone) {
        return Err(io::Error::other("Windows did not apply the requested time zone"));
    }
    Ok(())
}

pub(crate) fn set_region(region: &str) -> io::Result<()> {
    if user_region().as_deref() == Some(region) {
        return Ok(());
    }
    if !regions()?.iter().any(|code| code == region) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Unrecognized Windows country or region",
        ));
    }
    let wide: Vec<_> = region.encode_utf16().chain(std::iter::once(0)).collect();
    if unsafe { SetUserGeoName(wide.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if user_region().as_deref() != Some(region) {
        return Err(io::Error::other(
            "Windows did not apply the requested country or region",
        ));
    }
    Ok(())
}

fn time_zones() -> io::Result<Vec<(i32, String, String)>> {
    let mut zones = Vec::new();
    for index in 0.. {
        let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
        match unsafe { EnumDynamicTimeZoneInformation(index, &mut zone) } {
            ERROR_SUCCESS => {
                if let Some(id) = first_wide_string(&zone.TimeZoneKeyName) {
                    let name = first_wide_string(&zone.StandardName).unwrap_or_else(|| id.clone());
                    zones.push((-zone.Bias, id, name));
                }
            }
            ERROR_NO_MORE_ITEMS => break,
            error => return Err(io::Error::from_raw_os_error(error as i32)),
        }
    }
    zones.sort_unstable_by(|left, right| (&left.0, &left.2).cmp(&(&right.0, &right.2)));
    Ok(zones)
}

fn regions() -> io::Result<Vec<String>> {
    unsafe extern "system" fn collect(name: *const u16, data: LPARAM) -> i32 {
        let regions = unsafe { &mut *(data as *mut Vec<String>) };
        let length = (0..4).find(|index| unsafe { *name.add(*index) == 0 }).unwrap_or(4);
        if length != 0 && length < 4 {
            regions.push(String::from_utf16_lossy(unsafe {
                std::slice::from_raw_parts(name, length)
            }));
        }
        1
    }

    let mut names = Vec::new();
    if unsafe {
        EnumSystemGeoNames(
            GEOCLASS_NATION as u32,
            Some(collect),
            (&mut names as *mut Vec<String>) as LPARAM,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(names)
}

fn user_ui_language() -> Option<String> {
    let mut count = 0;
    let mut length = 0;
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, null_mut(), &mut length) } == 0 {
        return None;
    }
    let mut languages = vec![0; length as usize];
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, languages.as_mut_ptr(), &mut length) } == 0 {
        return None;
    }
    first_wide_string(&languages)
}

fn time_zone_name() -> Option<String> {
    let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
    if unsafe { GetDynamicTimeZoneInformation(&mut zone) } == TIME_ZONE_ID_INVALID {
        return None;
    }
    first_wide_string(&zone.TimeZoneKeyName).or_else(|| first_wide_string(&zone.StandardName))
}

fn user_region() -> Option<String> {
    let mut region = [0; 4];
    if unsafe { GetUserDefaultGeoName(region.as_mut_ptr(), region.len() as i32) } == 0 {
        return None;
    }
    first_wide_string(&region)
}

fn first_wide_string(buffer: &[u16]) -> Option<String> {
    let first = buffer.split(|code| *code == 0).next()?;
    (!first.is_empty()).then(|| String::from_utf16_lossy(first))
}
