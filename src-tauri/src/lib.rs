mod ai;
mod commands;
mod db;
mod ingest;
mod logs;
mod nbt;
mod recipe;
mod services;
mod settings;

use logs::LogDir;
use specta_typescript::Typescript;
use tauri::Manager;
use tauri_specta::{collect_commands, collect_events, Builder};
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

/// Shared between `run()` and the `export_bindings` test below, so
/// regenerating `bindings.ts` (CLAUDE.md: generated, never hand-written)
/// doesn't require launching the actual GUI app — `tauri-specta`'s command
/// list/export only needs this builder, not a running window.
fn build_specta_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .commands(collect_commands![
            commands::get_settings_status,
            commands::set_hypixel_api_key,
            commands::clear_hypixel_api_key,
            commands::set_coflnet_token,
            commands::clear_coflnet_token,
            commands::set_default_ign,
            commands::set_quick_forge_level,
            commands::set_forge_slot_count,
            commands::get_recent_logs,
            commands::get_bazaar_product,
            commands::search_bazaar,
            commands::get_bazaar_history,
            commands::get_bazaar_spreads,
            commands::get_lowest_bin,
            commands::get_sale_history,
            commands::get_auction_stats,
            commands::search_active_bins,
            commands::value_item_bytes,
            commands::value_item_by_id,
            commands::value_active_bin,
            commands::get_recipe_tree,
            commands::get_recipe_uses,
            commands::search_recipe_items,
            commands::list_forge_recipes,
            commands::get_forge_profit,
            commands::rank_forge_profits,
            commands::search_wiki,
            commands::get_wiki_article,
            commands::get_skyblock_time,
            commands::list_upcoming_events,
            commands::list_calendar_events,
            commands::set_calendar_event_enabled,
            commands::list_timers,
            commands::create_timer,
            commands::create_forge_timer,
            commands::cancel_timer,
            commands::dismiss_timer,
            commands::resolve_player,
            commands::list_profiles,
            commands::get_profile,
            commands::get_inventory_value,
            commands::list_tracked_players,
            commands::track_player,
            commands::untrack_player,
            commands::set_ai_provider,
            commands::set_ai_base_url,
            commands::set_ai_model,
            commands::set_ai_api_key,
            commands::clear_ai_api_key,
            commands::get_ollama_status,
            commands::stream_ai_chat,
            commands::compare_upgrade,
            commands::list_external_tools,
            commands::list_ai_tools,
            commands::create_chat_conversation,
            commands::list_chat_conversations,
            commands::get_chat_conversation,
            commands::append_chat_turns,
            commands::delete_chat_conversation,
        ])
        .events(collect_events![
            ingest::timers::TimerNotification,
            ai::provider::AiStreamEvent,
        ])
}

fn init_tracing(log_dir: &std::path::Path) -> tracing_appender::non_blocking::WorkerGuard {
    let file_appender = tracing_appender::rolling::daily(log_dir, "sbc.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let file_layer = fmt::layer().with_writer(non_blocking).with_ansi(false);
    let registry = tracing_subscriber::registry().with(filter).with(file_layer);

    #[cfg(debug_assertions)]
    registry.with(fmt::layer()).init();
    #[cfg(not(debug_assertions))]
    registry.init();

    guard
}

/// Regenerates `bindings.ts` without launching the GUI -- the `export_bindings`
/// test below does the same thing, but `cargo test` doesn't run on this
/// machine (docs/SPEC.md §9). A temporary `[[bin]]` target calls this
/// instead; delete that bin target once bindings are regenerated.
pub fn export_bindings_for_bin() {
    build_specta_builder()
        .export(Typescript::default(), "../src/services/bindings.ts")
        .expect("failed to export typescript bindings");
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let specta_builder = build_specta_builder();

    #[cfg(debug_assertions)]
    specta_builder
        .export(Typescript::default(), "../src/services/bindings.ts")
        .expect("failed to export typescript bindings");

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(specta_builder.invoke_handler())
        .setup(move |app| {
            specta_builder.mount_events(app);

            let log_dir = app.path().app_log_dir()?;
            std::fs::create_dir_all(&log_dir)?;
            let guard = init_tracing(&log_dir);
            app.manage(guard);
            app.manage(LogDir(log_dir));

            let app_data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&app_data_dir)?;
            let mut db = db::init(&app_data_dir.join("sbc.db"))?;
            ingest::calendar::seed(db.0.get_mut().expect("db mutex poisoned"))?;
            app.manage(db);

            ingest::spawn_all(app.handle().clone());

            tracing::info!("sbc started");
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regenerates `../src/services/bindings.ts` without launching the GUI
    /// app -- `run()` only exports it as a side effect of actually starting
    /// Tauri, which needs a window. Run `cargo test export_bindings` after
    /// any command signature or specta-typed struct change.
    #[test]
    fn export_bindings() {
        build_specta_builder()
            .export(Typescript::default(), "../src/services/bindings.ts")
            .expect("failed to export typescript bindings");
    }
}
