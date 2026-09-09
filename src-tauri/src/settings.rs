use keyring::Entry;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::db::queries;

const KEYCHAIN_SERVICE: &str = "dev.sbc.app";
const HYPIXEL_KEY_USER: &str = "hypixel_api_key";
const COFLNET_TOKEN_USER: &str = "coflnet_token";
const DEFAULT_IGN_META_KEY: &str = "default_ign";

#[derive(Debug, Error)]
pub enum SettingsError {
    #[error("keychain error: {0}")]
    Keyring(#[from] keyring::Error),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct SettingsStatus {
    pub hypixel_api_key_set: bool,
    pub coflnet_token_set: bool,
    pub default_ign: Option<String>,
}

fn entry(user: &str) -> Result<Entry, SettingsError> {
    Ok(Entry::new(KEYCHAIN_SERVICE, user)?)
}

fn is_set(user: &str) -> Result<bool, SettingsError> {
    match entry(user)?.get_password() {
        Ok(_) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn clear(user: &str) -> Result<(), SettingsError> {
    match entry(user)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub fn get_status(conn: &Connection) -> Result<SettingsStatus, SettingsError> {
    Ok(SettingsStatus {
        hypixel_api_key_set: is_set(HYPIXEL_KEY_USER)?,
        coflnet_token_set: is_set(COFLNET_TOKEN_USER)?,
        default_ign: queries::get_meta(conn, DEFAULT_IGN_META_KEY)?,
    })
}

pub fn set_hypixel_api_key(key: &str) -> Result<(), SettingsError> {
    entry(HYPIXEL_KEY_USER)?.set_password(key)?;
    Ok(())
}

pub fn clear_hypixel_api_key() -> Result<(), SettingsError> {
    clear(HYPIXEL_KEY_USER)
}

pub fn set_coflnet_token(token: &str) -> Result<(), SettingsError> {
    entry(COFLNET_TOKEN_USER)?.set_password(token)?;
    Ok(())
}

pub fn clear_coflnet_token() -> Result<(), SettingsError> {
    clear(COFLNET_TOKEN_USER)
}

pub fn set_default_ign(conn: &Connection, ign: &str) -> Result<(), SettingsError> {
    queries::set_meta(conn, DEFAULT_IGN_META_KEY, ign)?;
    Ok(())
}
