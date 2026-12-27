// Opens an address or a folder with the program the system has for it. Linux
// calls xdg-open and its relatives directly: the plugin of Tauri needs a D-Bus
// library there that has a known vulnerability (RUSTSEC-2026-0724).

use std::path::Path;

use tauri::AppHandle;

type Result<T> = std::result::Result<T, String>;

#[cfg(target_os = "linux")]
mod system {
    use super::*;

    pub(crate) fn address(_app: &AppHandle, url: &str) -> Result<()> {
        open::that_detached(url).map_err(|e| e.to_string())
    }

    pub(crate) fn folder(_app: &AppHandle, path: &Path) -> Result<()> {
        path.metadata().map_err(|e| e.to_string())?;
        open::that_detached(path).map_err(|e| e.to_string())
    }

    /// The folder the file is in; only D-Bus could mark the file as well.
    pub(crate) fn file_in_folder(app: &AppHandle, path: &Path) -> Result<()> {
        folder(app, path.parent().unwrap_or(path))
    }
}

#[cfg(not(target_os = "linux"))]
mod system {
    use super::*;
    use tauri_plugin_opener::OpenerExt;

    pub(crate) fn address(app: &AppHandle, url: &str) -> Result<()> {
        app.opener()
            .open_url(url, None::<&str>)
            .map_err(|e| e.to_string())
    }

    pub(crate) fn folder(app: &AppHandle, path: &Path) -> Result<()> {
        app.opener()
            .open_path(path.display().to_string(), None::<&str>)
            .map_err(|e| e.to_string())
    }

    pub(crate) fn file_in_folder(app: &AppHandle, path: &Path) -> Result<()> {
        app.opener()
            .reveal_item_in_dir(path)
            .map_err(|e| e.to_string())
    }
}

pub(crate) use system::{address, file_in_folder, folder};
