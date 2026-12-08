//! Thin Tauri wrappers: each command forwards to one `Api` method.
//! Keep logic out of here so it stays testable without a webview.

use omnia_api::{ApiError, AppInfo, Preferences, ThemePreference};
use tauri::State;

use crate::Core;

#[tauri::command]
pub fn app_info(core: State<'_, Core>) -> Result<AppInfo, ApiError> {
    core.api()?.app_info()
}

#[tauri::command]
pub fn preferences(core: State<'_, Core>) -> Result<Preferences, ApiError> {
    core.api()?.preferences()
}

#[tauri::command]
pub fn set_theme(core: State<'_, Core>, theme: ThemePreference) -> Result<Preferences, ApiError> {
    core.api()?.set_theme(theme)
}
