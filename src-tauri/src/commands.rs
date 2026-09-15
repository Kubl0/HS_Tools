use tauri::{AppHandle, State};

use crate::ai::provider::{self, ChatConfig, ChatTurn};
use crate::ai::tools as ai_tools;
use crate::db::Db;
use crate::logs::{self, LogDir};
use crate::services::auctions;
use crate::services::bazaar;
use crate::services::calendar;
use crate::services::chat;
use crate::services::craft;
use crate::services::external_tools;
use crate::services::forge;
use crate::services::profile;
use crate::services::timers;
use crate::services::valuation;
use crate::services::wiki;
use crate::settings;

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
pub fn set_quick_forge_level(db: State<'_, Db>, level: i32) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    settings::set_quick_forge_level(&conn, level).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_forge_slot_count(db: State<'_, Db>, count: i32) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    settings::set_forge_slot_count(&conn, count).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_ai_provider(db: State<'_, Db>, provider: String) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    settings::set_ai_provider(&conn, &provider).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_ai_base_url(db: State<'_, Db>, base_url: String) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    settings::set_ai_base_url(&conn, &base_url).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_ai_model(db: State<'_, Db>, model: String) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    settings::set_ai_model(&conn, &model).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_ai_api_key(key: String) -> Result<(), String> {
    settings::set_ai_api_key(&key).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn clear_ai_api_key() -> Result<(), String> {
    settings::clear_ai_api_key().map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn get_recent_logs(log_dir: State<'_, LogDir>, max_lines: u32) -> Result<Vec<String>, String> {
    logs::tail(&log_dir.0, max_lines as usize).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn get_bazaar_product(
    db: State<'_, Db>,
    product_id: String,
) -> Result<Option<bazaar::BazaarQuote>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    bazaar::get_bazaar_product(&conn, &product_id).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn search_bazaar(
    db: State<'_, Db>,
    query: String,
    limit: u32,
) -> Result<Vec<bazaar::BazaarQuote>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    bazaar::search_bazaar(&conn, &query, limit as usize).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn get_bazaar_history(
    db: State<'_, Db>,
    product_id: String,
    interval: String,
    from: f64,
    to: f64,
) -> Result<Vec<bazaar::Candle>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    bazaar::get_bazaar_history(&conn, &product_id, &interval, from as i64, to as i64)
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn get_bazaar_spreads(
    db: State<'_, Db>,
    min_volume: f64,
    limit: u32,
) -> Result<Vec<bazaar::SpreadRow>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    bazaar::get_bazaar_spreads(&conn, min_volume as i64, limit as usize).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn get_lowest_bin(
    db: State<'_, Db>,
    item_id: String,
) -> Result<Option<auctions::PriceQuote>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    auctions::get_lowest_bin(&conn, &item_id).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn get_sale_history(
    db: State<'_, Db>,
    item_id: String,
    days: u32,
) -> Result<Vec<auctions::Sale>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    auctions::get_sale_history(&conn, &item_id, days as i64).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn get_auction_stats(
    db: State<'_, Db>,
    item_id: String,
    days: u32,
) -> Result<auctions::AuctionStats, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    auctions::get_auction_stats(&conn, &item_id, days as i64).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn search_active_bins(
    db: State<'_, Db>,
    query: String,
    limit: u32,
) -> Result<Vec<auctions::ActiveBinRef>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    auctions::search_active_bins(&conn, &query, limit as usize).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn value_item_bytes(
    db: State<'_, Db>,
    item_bytes: String,
) -> Result<Option<valuation::ItemValuation>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    Ok(valuation::value_item_bytes(&conn, &item_bytes))
}

#[tauri::command]
#[specta::specta]
pub fn value_item_by_id(
    db: State<'_, Db>,
    item_id: String,
) -> Result<valuation::ItemValuation, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    Ok(valuation::value_item_by_id(&conn, &item_id))
}

#[tauri::command]
#[specta::specta]
pub fn value_active_bin(
    db: State<'_, Db>,
    listing: auctions::ActiveBinRef,
) -> Result<valuation::ItemValuation, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    Ok(valuation::value_active_bin(&conn, &listing))
}

#[tauri::command]
#[specta::specta]
pub fn get_recipe_tree(
    db: State<'_, Db>,
    item_id: String,
    depth: u32,
) -> Result<Option<craft::RecipeNode>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    craft::get_recipe_tree(&conn, &item_id, depth).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn get_recipe_uses(
    db: State<'_, Db>,
    item_id: String,
) -> Result<Vec<craft::ItemSummary>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    craft::get_recipe_uses(&conn, &item_id).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn search_recipe_items(
    db: State<'_, Db>,
    query: String,
    limit: u32,
) -> Result<Vec<craft::ItemSummary>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    craft::search_recipe_items(&conn, &query, limit as usize).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn list_forge_recipes(db: State<'_, Db>) -> Result<Vec<forge::ForgeRecipe>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    forge::list_forge_recipes(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn get_forge_profit(
    db: State<'_, Db>,
    recipe_id: String,
    quick_forge_level: i32,
) -> Result<Option<forge::ForgeProfit>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    forge::get_forge_profit(&conn, &recipe_id, quick_forge_level).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn rank_forge_profits(
    db: State<'_, Db>,
    quick_forge_level: i32,
    min_margin: Option<f64>,
) -> Result<Vec<forge::ForgeProfit>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    forge::rank_forge_profits(&conn, quick_forge_level, min_margin).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn search_wiki(query: String, limit: u32) -> Result<Vec<wiki::WikiHit>, String> {
    wiki::search_wiki(&query, limit as usize)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn get_wiki_article(
    db: State<'_, Db>,
    source: String,
    title: String,
) -> Result<Option<wiki::WikiArticle>, String> {
    wiki::get_wiki_article(&db, &source, &title)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn get_skyblock_time() -> calendar::SkyBlockClock {
    calendar::get_skyblock_time()
}

#[tauri::command]
#[specta::specta]
pub fn list_upcoming_events(
    db: State<'_, Db>,
    within_hours: i32,
) -> Result<Vec<calendar::CalendarEvent>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    calendar::list_upcoming_events(&conn, within_hours).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn list_calendar_events(db: State<'_, Db>) -> Result<Vec<calendar::CalendarEvent>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    calendar::list_all_events(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn set_calendar_event_enabled(
    db: State<'_, Db>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    calendar::set_calendar_event_enabled(&conn, &id, enabled).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn list_timers(db: State<'_, Db>) -> Result<Vec<timers::Timer>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    timers::list_timers(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn create_timer(
    db: State<'_, Db>,
    label: String,
    duration_secs: Option<i32>,
    target_at: Option<f64>,
    repeat_secs: Option<i32>,
    notify: bool,
) -> Result<timers::Timer, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    timers::create_timer(&conn, &label, duration_secs, target_at, repeat_secs, notify)
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn create_forge_timer(
    db: State<'_, Db>,
    recipe_id: String,
    quick_forge_level: i32,
) -> Result<Option<timers::Timer>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    timers::create_forge_timer(&conn, &recipe_id, quick_forge_level).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn cancel_timer(db: State<'_, Db>, id: i32) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    timers::cancel_timer(&conn, id).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn dismiss_timer(db: State<'_, Db>, id: i32) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    timers::dismiss_timer(&conn, id).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn resolve_player(
    db: State<'_, Db>,
    ign: String,
) -> Result<Option<profile::PlayerRef>, String> {
    profile::resolve_player(&db, &ign)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn list_profiles(
    db: State<'_, Db>,
    ign: String,
) -> Result<Option<Vec<profile::ProfileRef>>, String> {
    profile::list_profiles(&db, &ign)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn get_profile(
    db: State<'_, Db>,
    ign: String,
    profile_name: Option<String>,
) -> Result<Option<profile::ProfileSummary>, String> {
    profile::get_profile(&db, &ign, profile_name.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn get_inventory_value(
    db: State<'_, Db>,
    ign: String,
    profile_name: Option<String>,
) -> Result<Option<profile::InventoryValueSummary>, String> {
    profile::get_inventory_value(&db, &ign, profile_name.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn list_tracked_players(db: State<'_, Db>) -> Result<Vec<profile::TrackedPlayer>, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    profile::list_tracked_players(&conn).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn track_player(
    db: State<'_, Db>,
    ign: String,
) -> Result<Option<profile::TrackedPlayer>, String> {
    profile::track_player(&db, &ign)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn untrack_player(db: State<'_, Db>, uuid: String) -> Result<(), String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    profile::untrack_player(&conn, &uuid).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn get_ollama_status(base_url: String, model: String) -> provider::OllamaStatus {
    provider::check_ollama_status(&base_url, &model).await
}

/// Streams one provider turn, emitting `AiStreamEvent`s (text deltas,
/// completed tool calls, done/error) as they arrive. The frontend owns the
/// tool-use loop: on `ToolCallReady` it invokes the real command of that
/// name directly (the same commands this file already exposes -- a tool's
/// name *is* its command name, §5), appends a `ChatTurn::ToolResult`, and
/// calls this again for the next round, up to its own 8-round cap
/// (docs/SPEC.md §6) -- this command only ever performs one provider round
/// trip, it has no loop or cap of its own.
#[tauri::command]
#[specta::specta]
pub async fn stream_ai_chat(
    app: AppHandle,
    request_id: String,
    config: ChatConfig,
    turns: Vec<ChatTurn>,
    tools: Vec<provider::AiToolDef>,
) -> Result<(), String> {
    use tauri_specta::Event;

    let mut on_event = |kind: provider::AiStreamEventKind| {
        let event = provider::AiStreamEvent {
            request_id: request_id.clone(),
            kind,
        };
        if let Err(e) = event.emit(&app) {
            tracing::warn!(error = %e, "failed to emit ai-stream event");
        }
    };
    provider::stream_chat(&config, &turns, &tools, &mut on_event)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn compare_upgrade(
    db: State<'_, Db>,
    from: auctions::ActiveBinRef,
    to: auctions::ActiveBinRef,
) -> Result<valuation::UpgradeVerdict, String> {
    let conn = db.0.lock().map_err(|e| e.to_string())?;
    Ok(valuation::compare_upgrade_active_bins(&conn, &from, &to))
}

#[tauri::command]
#[specta::specta]
pub fn list_external_tools() -> Vec<external_tools::ExternalTool> {
    external_tools::list_external_tools()
}

/// The AI-facing tool catalog (docs/SPEC.md §5, §8 M5): name, description,
/// and JSON-Schema input shape for every tool this build exposes. The
/// frontend fetches this once per chat session and sends it straight
/// through as the provider request's `tools` list -- it never hand-builds
/// tool schemas itself.
#[tauri::command]
#[specta::specta]
pub fn list_ai_tools() -> Vec<provider::AiToolDef> {
    ai_tools::list_ai_tools()
}

// --- Chat conversation persistence (docs/SPEC.md §6, §8 M5 5c) -----------

#[tauri::command]
#[specta::specta]
pub fn create_chat_conversation(
    db: State<'_, Db>,
    title: String,
    provider: String,
    model: String,
) -> Result<i32, String> {
    chat::create_conversation(&db, &title, &provider, &model).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn list_chat_conversations(db: State<'_, Db>) -> Result<Vec<chat::ChatConversationRef>, String> {
    chat::list_conversations(&db).map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn get_chat_conversation(
    db: State<'_, Db>,
    id: i32,
) -> Result<Option<chat::ChatConversationDetail>, String> {
    chat::get_conversation(&db, id).map_err(|e| e.to_string())
}

/// `turns` are appended verbatim, in order; `hit_round_cap`/`number_flags_json`
/// apply only to the last entry (see `services::chat`'s doc comment) --
/// the caller (`useChatSession.ts`) always passes the full set of new turns
/// produced by one user-message cycle, ending in the synthesized final
/// Assistant text turn.
#[tauri::command]
#[specta::specta]
pub fn append_chat_turns(
    db: State<'_, Db>,
    conversation_id: i32,
    turns: Vec<ChatTurn>,
    hit_round_cap: bool,
    number_flags_json: Option<String>,
) -> Result<(), String> {
    chat::append_turns(
        &db,
        conversation_id,
        &turns,
        hit_round_cap,
        number_flags_json.as_deref(),
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn delete_chat_conversation(db: State<'_, Db>, id: i32) -> Result<(), String> {
    chat::delete_conversation(&db, id).map_err(|e| e.to_string())
}
