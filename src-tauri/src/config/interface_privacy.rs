#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
static HIDDEN: AtomicBool = AtomicBool::new(false);

pub(crate) fn is_hidden() -> bool {
    #[cfg(windows)]
    return HIDDEN.load(Ordering::Acquire);
    #[cfg(not(windows))]
    false
}

#[cfg(windows)]
fn marker_path() -> anyhow::Result<std::path::PathBuf> {
    Ok(crate::utils::dirs::app_home_dir()?.join(".interface-hidden"))
}

#[cfg(windows)]
pub(crate) fn initialize() -> anyhow::Result<()> {
    let hidden = marker_path().and_then(|path| Ok(path.try_exists()?));
    HIDDEN.store(hidden.as_ref().copied().unwrap_or(true), Ordering::Release);
    hidden.map(|_| ())
}

#[cfg(windows)]
pub(crate) fn set_hidden(hidden: bool) -> anyhow::Result<()> {
    let path = marker_path()?;
    if hidden {
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
    } else if let Err(error) = std::fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error.into());
    }
    HIDDEN.store(hidden, Ordering::Release);
    Ok(())
}
