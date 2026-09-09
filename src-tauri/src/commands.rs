use std::collections::HashMap;
use tauri::State;

use crate::db::{Db, queries};
use crate::logs::{self, LogDir};
use crate::settings;

const PANEL_LAYOUT_META_KEY: &str = "panel_layout";

/// Panel id -> flexGrow value, matching react-resizable-panels' `Layout` type.
pub type PanelLayout = HashMap<String, f64>;

#[tauri::command]
#[specta::specta]
pub fn get_settings_status(db: State<'_, Db>) -> Result<settings::SettingsStatus, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    settings::get_status(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_hypixel_api_key(key: String) -> Result<(), String> {
    settings::set_hypixel_api_key(&key).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn clear_hypixel_api_key() -> Result<(), String> {
    settings::clear_hypixel_api_key().map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_coflnet_token(token: String) -> Result<(), String> {
    settings::set_coflnet_token(&token).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn clear_coflnet_token() -> Result<(), String> {
    settings::clear_coflnet_token().map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_default_ign(db: State<'_, Db>, ign: String) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    settings::set_default_ign(&conn, &ign).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn get_panel_layout(db: State<'_, Db>) -> Result<Option<PanelLayout>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    let raw = queries::get_meta(&conn, PANEL_LAYOUT_META_KEY).map_err(|e| e.to_string())?;
    match raw {
        Some(json) => serde_json::from_str(&json).map_err(|e| e.to_string()),
        None => Ok(None),
    }
}

#[tauri::command]
#[specta::specta]
pub fn set_panel_layout(db: State<'_, Db>, layout: PanelLayout) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    let json = serde_json::to_string(&layout).map_err(|e| e.to_string())?;
    queries::set_meta(&conn, PANEL_LAYOUT_META_KEY, &json).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn get_recent_logs(log_dir: State<'_, LogDir>, max_lines: u32) -> Result<Vec<String>, String> {
    logs::tail(&log_dir.0, max_lines as usize).map_err(|e| e.to_string())
}
