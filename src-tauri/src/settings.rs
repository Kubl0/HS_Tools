use keyring::Entry;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::db::queries;

const KEYCHAIN_SERVICE: &str = "dev.sbc.app";
const HYPIXEL_KEY_USER: &str = "hypixel_api_key";
const COFLNET_TOKEN_USER: &str = "coflnet_token";
const AI_API_KEY_USER: &str = "ai_api_key";
const DEFAULT_IGN_META_KEY: &str = "default_ign";
const QUICK_FORGE_LEVEL_META_KEY: &str = "quick_forge_level";
const FORGE_SLOT_COUNT_META_KEY: &str = "forge_slot_count";
const AI_PROVIDER_META_KEY: &str = "ai_provider";
const AI_BASE_URL_META_KEY: &str = "ai_base_url";
const AI_MODEL_META_KEY: &str = "ai_model";

/// Local, zero-cost, no external network dependency by default (docs/SPEC.md
/// §10 "AI provider default") — Ollama's own OpenAI-compatible endpoint.
pub const DEFAULT_AI_PROVIDER: &str = "ollama";
pub const DEFAULT_AI_BASE_URL: &str = "http://localhost:11434";
/// Suggested, not enforced -- whatever the user actually has pulled locally
/// is what `ai::provider::check_ollama_status` reports against. Empty means
/// "not yet chosen," rendered as a picker in the UI, not a silent guess.
pub const DEFAULT_AI_MODEL: &str = "";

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
    /// The user's own Quick Forge perk level (docs/SPEC.md §8 M2c) — passed
    /// into `get_forge_profit`/`rank_forge_profits` by the frontend, never
    /// read from settings inside the service layer itself (those functions
    /// take the level as an explicit parameter so they stay pure DB reads).
    /// `0` (no perk) if never set.
    pub quick_forge_level: i32,
    /// Forge slots the user currently has (2 at HotM Tier 2, +1 per tier up
    /// to 7 — SPEC.md §3.6-adjacent Forge mechanics). `0` if never set; the
    /// Forge panel treats that as "ask the user," not "zero slots."
    pub forge_slot_count: i32,
    /// `"ollama" | "openai_compat" | "anthropic"` (docs/SPEC.md §6). Defaults
    /// to `"ollama"` -- local-first, zero cost, no external network
    /// dependency for the AI chat's provider call itself (§10).
    pub ai_provider: String,
    /// Meaningless for `"anthropic"` (fixed to api.anthropic.com); the
    /// endpoint for `"ollama"` (default `http://localhost:11434`) or
    /// `"openai_compat"` (e.g. an OpenRouter base URL).
    pub ai_base_url: String,
    /// Model name/tag as the provider expects it (e.g. `"qwen3-coder:30b"`
    /// for Ollama). Empty until the user picks one -- never a silent guess.
    pub ai_model: String,
    /// Ignored by Ollama, required by `openai_compat`/`anthropic`.
    pub ai_api_key_set: bool,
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

fn get_value(user: &str) -> Result<Option<String>, SettingsError> {
    match entry(user)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn clear(user: &str) -> Result<(), SettingsError> {
    match entry(user)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn get_meta_i32(conn: &Connection, key: &str) -> Result<i32, SettingsError> {
    Ok(queries::get_meta(conn, key)?
        .and_then(|v| v.parse().ok())
        .unwrap_or(0))
}

pub fn get_status(conn: &Connection) -> Result<SettingsStatus, SettingsError> {
    Ok(SettingsStatus {
        hypixel_api_key_set: is_set(HYPIXEL_KEY_USER)?,
        coflnet_token_set: is_set(COFLNET_TOKEN_USER)?,
        default_ign: queries::get_meta(conn, DEFAULT_IGN_META_KEY)?,
        quick_forge_level: get_meta_i32(conn, QUICK_FORGE_LEVEL_META_KEY)?,
        forge_slot_count: get_meta_i32(conn, FORGE_SLOT_COUNT_META_KEY)?,
        ai_provider: queries::get_meta(conn, AI_PROVIDER_META_KEY)?
            .unwrap_or_else(|| DEFAULT_AI_PROVIDER.to_string()),
        ai_base_url: queries::get_meta(conn, AI_BASE_URL_META_KEY)?
            .unwrap_or_else(|| DEFAULT_AI_BASE_URL.to_string()),
        ai_model: queries::get_meta(conn, AI_MODEL_META_KEY)?
            .unwrap_or_else(|| DEFAULT_AI_MODEL.to_string()),
        ai_api_key_set: is_set(AI_API_KEY_USER)?,
    })
}

pub fn set_ai_provider(conn: &Connection, provider: &str) -> Result<(), SettingsError> {
    queries::set_meta(conn, AI_PROVIDER_META_KEY, provider)?;
    Ok(())
}

pub fn set_ai_base_url(conn: &Connection, base_url: &str) -> Result<(), SettingsError> {
    queries::set_meta(conn, AI_BASE_URL_META_KEY, base_url)?;
    Ok(())
}

pub fn set_ai_model(conn: &Connection, model: &str) -> Result<(), SettingsError> {
    queries::set_meta(conn, AI_MODEL_META_KEY, model)?;
    Ok(())
}

pub fn set_ai_api_key(key: &str) -> Result<(), SettingsError> {
    entry(AI_API_KEY_USER)?.set_password(key)?;
    Ok(())
}

pub fn clear_ai_api_key() -> Result<(), SettingsError> {
    clear(AI_API_KEY_USER)
}

/// Internal-only accessor (never exposed to the frontend, unlike
/// `SettingsStatus.ai_api_key_set`) -- same write-only pattern as
/// `get_hypixel_api_key`. `ai::provider` is the one caller: it attaches this
/// to outbound `openai_compat`/`anthropic` requests, never to `ollama` ones.
pub(crate) fn get_ai_api_key() -> Result<Option<String>, SettingsError> {
    get_value(AI_API_KEY_USER)
}

pub fn set_hypixel_api_key(key: &str) -> Result<(), SettingsError> {
    entry(HYPIXEL_KEY_USER)?.set_password(key)?;
    Ok(())
}

pub fn clear_hypixel_api_key() -> Result<(), SettingsError> {
    clear(HYPIXEL_KEY_USER)
}

/// Internal-only accessor (never exposed to the frontend, unlike
/// `SettingsStatus.hypixel_api_key_set`) -- the one place `services::profile`
/// reads the key back out to attach to a keyed Hypixel request.
pub(crate) fn get_hypixel_api_key() -> Result<Option<String>, SettingsError> {
    get_value(HYPIXEL_KEY_USER)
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

pub fn set_quick_forge_level(conn: &Connection, level: i32) -> Result<(), SettingsError> {
    queries::set_meta(conn, QUICK_FORGE_LEVEL_META_KEY, &level.to_string())?;
    Ok(())
}

pub fn set_forge_slot_count(conn: &Connection, count: i32) -> Result<(), SettingsError> {
    queries::set_meta(conn, FORGE_SLOT_COUNT_META_KEY, &count.to_string())?;
    Ok(())
}
