//! AI-facing tool metadata (docs/SPEC.md §5, §8 M5).
//!
//! Tool *execution* has no registry here — the frontend invokes the exact
//! same `#[tauri::command]`s `commands.rs` already exposes, by name, since
//! each tool's name below is that command's real name (kept 1:1 wherever a
//! real command exists; where §5 named something that was never built
//! separately -- `search_items`/`get_item`/`get_craft_cost`/
//! `compare_craft_vs_buy` -- this reuses the real function that already
//! covers the same capability, same precedent M2's own notes already
//! recorded for `get_recipe_tree`). This module only builds the
//! `input_schema` each tool needs, via `schemars` on small `Params` structs
//! mirroring each command's real parameter list — never hand-typed JSON
//! Schema — plus a handful of existing response-carrying structs
//! (`ActiveBinRef`) reused directly where a tool's input *is* a prior tool's
//! output.
//!
//! Field names are `camelCase` (`rename_all`) because that's what Tauri's
//! own IPC layer expects for command arguments — confirmed against this
//! project's own generated `bindings.ts`
//! (`__TAURI_INVOKE("get_bazaar_history", { productId, interval, from, to
//! })`), not assumed. Struct-shaped params (`ActiveBinRef`) keep their
//! existing snake_case field names instead, since command *argument* names
//! get case-converted by Tauri but a struct's own JSON shape doesn't.

// Every `*Params` struct below exists only so `schemars` can derive a real
// JSON Schema from it -- nothing ever constructs or deserializes one
// (tool *execution* invokes the real Tauri command directly with the
// model's raw JSON args, per this module's own doc comment), so their
// fields are never "read" from the compiler's point of view.
#![allow(dead_code)]

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value as Json;

use crate::services::auctions::ActiveBinRef;

use super::provider::AiToolDef;

/// JSON-encoded, not `serde_json::Value` -- specta's `serde_json::Value`
/// mapping always models an `i64`/`u64` arm (see `provider::ToolCall`'s doc
/// comment), which trips its BigInt-export guard even though a JSON Schema
/// document never actually carries one.
fn tool_schema<T: JsonSchema>() -> String {
    let schema = schemars::gen::SchemaGenerator::default().into_root_schema_for::<T>();
    let mut value = serde_json::to_value(schema).unwrap_or(Json::Object(Default::default()));
    if let Json::Object(map) = &mut value {
        map.remove("$schema");
        map.remove("title");
        map.remove("definitions");
    }
    serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_string())
}

macro_rules! tool {
    ($tools:expr, $name:literal, $description:literal, $params:ty) => {
        $tools.push(AiToolDef {
            name: $name.to_string(),
            description: $description.to_string(),
            input_schema_json: tool_schema::<$params>(),
        });
    };
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct NoParams {}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct ProductIdParams {
    /// Bazaar product id, e.g. `"ENCHANTED_REDSTONE"`, `"HYPERION"` (most
    /// weapons/armor aren't bazaar-tradeable -- use search first).
    product_id: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct SearchParams {
    query: String,
    limit: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct BazaarHistoryParams {
    product_id: String,
    /// `"5m"`, `"1h"`, or `"1d"` candle interval.
    interval: String,
    /// Unix seconds, range start.
    from: f64,
    /// Unix seconds, range end.
    to: f64,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct BazaarSpreadsParams {
    /// Minimum combined buy+sell order volume to include -- filters out
    /// illiquid products a flip couldn't actually fill.
    min_volume: f64,
    limit: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct ItemIdParams {
    /// SkyBlock item id, e.g. `"HYPERION"`, not the display name.
    item_id: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct SaleHistoryParams {
    item_id: String,
    /// Lookback window in days.
    days: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct RecipeTreeParams {
    item_id: String,
    /// How many ingredient levels to expand (0 = just this item's own
    /// recipe, no sub-recipes).
    depth: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct ForgeProfitParams {
    recipe_id: String,
    /// The player's Quick Forge perk level (0 = not unlocked).
    quick_forge_level: i32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct RankForgeProfitsParams {
    quick_forge_level: i32,
    /// Only include recipes at or above this coins/hour margin. Omit for no
    /// filter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    min_margin: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct UpcomingEventsParams {
    /// Only events starting within this many hours from now (plus any event
    /// already in progress).
    within_hours: i32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct CreateTimerParams {
    label: String,
    /// Seconds from now. Give either this or `targetAt`, not both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    duration_secs: Option<i32>,
    /// Absolute unix-seconds target instead of a relative duration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target_at: Option<f64>,
    /// Re-arm this many seconds after firing, if the timer should repeat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repeat_secs: Option<i32>,
    /// Whether to show an OS notification when it fires.
    notify: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct CancelTimerParams {
    id: i32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct ItemBytesParams {
    /// Raw base64 item NBT blob (the format Hypixel/SkyBlock uses for a
    /// single stored item), if the user pasted one directly.
    item_bytes: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct ActiveBinParams {
    /// A listing object exactly as returned by a prior `search_active_bins`
    /// call — pass it back unmodified, don't reconstruct it.
    listing: ActiveBinRef,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct CompareUpgradeParams {
    /// The item the player currently has, as returned by
    /// `search_active_bins`.
    from: ActiveBinRef,
    /// The item they're considering upgrading to, same shape.
    to: ActiveBinRef,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct IgnParams {
    /// Minecraft in-game name.
    ign: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct GetProfileParams {
    /// Minecraft in-game name.
    ign: String,
    /// Named profile (e.g. `"Kiwi"`); omit for the player's currently
    /// selected profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile_name: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct WikiSearchParams {
    query: String,
    limit: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct WikiArticleParams {
    /// `"fandom"` or `"mcwiki"`, from a prior `search_wiki` result.
    source: String,
    title: String,
}

/// Every AI-facing tool this build exposes, matching docs/SPEC.md §5 (see
/// this module's own doc comment for the handful of intentional renames).
#[allow(clippy::vec_init_then_push)] // each `tool!` call differs in type param + literals -- not a `vec![]`-able list
pub fn list_ai_tools() -> Vec<AiToolDef> {
    let mut tools = Vec::new();

    // bazaar
    tool!(tools, "get_bazaar_product", "Latest bazaar buy/sell price and order-book depth for one product id. Use when the user names a specific bazaar-tradeable item (raw materials, enchanted materials, potions -- not gear/pets).", ProductIdParams);
    tool!(tools, "search_bazaar", "Fuzzy-search bazaar products by name when you don't have the exact product id.", SearchParams);
    tool!(tools, "get_bazaar_history", "Historical bazaar price candles for a product over a time range, at 5m/1h/1d resolution.", BazaarHistoryParams);
    tool!(tools, "get_bazaar_spreads", "Ranked bazaar buy/sell spread candidates (flip opportunities) above a minimum order volume.", BazaarSpreadsParams);

    // auctions
    tool!(tools, "get_lowest_bin", "Cheapest current active BIN (buy-it-now) listing for an item id.", ItemIdParams);
    tool!(tools, "get_sale_history", "Recent completed auction house sales for an item id, newest first.", SaleHistoryParams);
    tool!(tools, "get_auction_stats", "Median/p25/p75 sale price for an item id over a lookback window -- use this for \"what's a fair price\" questions, not a single sale.", SaleHistoryParams);
    tool!(tools, "search_active_bins", "Fuzzy-search currently-active BIN auction listings by item name. Use this before value_active_bin or compare_upgrade -- those need a real listing object from here.", SearchParams);

    // items / recipes (search_items / get_item from §5 are covered by these two -- no separate functions exist, same as §5's get_craft_cost/compare_craft_vs_buy being covered by get_recipe_tree)
    tool!(tools, "search_recipe_items", "Fuzzy-search known SkyBlock items by name or id.", SearchParams);
    tool!(tools, "get_recipe_tree", "An item's crafting recipe tree with the current cheapest acquisition cost per ingredient (bazaar/BIN/sale-median/NPC). Also the right tool for \"how much does X cost to craft\" and \"what's the best recipe for X\" questions.", RecipeTreeParams);
    tool!(tools, "get_recipe_uses", "Reverse lookup: every item that uses the given item as a crafting ingredient. Use for \"what can I make with N of this\" questions.", ItemIdParams);

    // forge
    tool!(tools, "list_forge_recipes", "Every known Forge recipe (inputs, output, base duration, HOTM unlock level).", NoParams);
    tool!(tools, "get_forge_profit", "Coins/hour profitability for one Forge recipe at a given Quick Forge level.", ForgeProfitParams);
    tool!(tools, "rank_forge_profits", "Every Forge recipe ranked by coins/hour at a given Quick Forge level. Use for \"what should I forge right now\" questions.", RankForgeProfitsParams);

    // timers & calendar
    tool!(tools, "get_skyblock_time", "The current in-game SkyBlock date and time.", NoParams);
    tool!(tools, "list_upcoming_events", "Upcoming SkyBlock calendar events (Dark Auction, Jacob's Contest, Bank Interest, etc.) within a lookahead window.", UpcomingEventsParams);
    tool!(tools, "list_timers", "The user's currently active manual/forge timers.", NoParams);
    tool!(tools, "create_timer", "Create a manual countdown timer, e.g. for \"remind me in 40 minutes\". Give duration_secs for a relative time or target_at for an absolute one, not both.", CreateTimerParams);
    tool!(tools, "cancel_timer", "Cancel an active timer by id.", CancelTimerParams);

    // external tools
    tool!(tools, "list_external_tools", "Lists embedded community panels this app has (e.g. Sky Mutations) that this AI cannot see into or query directly. ALWAYS call this before answering any question about mutations, the greenhouse planner, or anything else one of these panels owns, and redirect the user there instead of guessing at mechanics from memory.", NoParams);

    // valuation
    tool!(tools, "value_item_by_id", "Rough value of an item by its bare skyblock id only (base price, no enchants/reforges/stars -- use value_active_bin instead when a real listing is available, it prices the full item).", ItemIdParams);
    tool!(tools, "value_item_bytes", "Full modifier-by-modifier valuation of a raw base64 item NBT blob the user pasted directly.", ItemBytesParams);
    tool!(tools, "value_active_bin", "Full modifier-by-modifier valuation (sbc valuation, not networth) of a real active auction listing from search_active_bins.", ActiveBinParams);
    tool!(tools, "compare_upgrade", "Cost delta and stat delta between two real active auction listings -- the tool for \"is upgrading from X to Y worth it\".", CompareUpgradeParams);

    // profile
    tool!(tools, "list_profiles", "A player's SkyBlock profiles (cute names, game mode) by IGN.", IgnParams);
    tool!(tools, "get_profile", "A player's skills/slayers/dungeons/collections/HOTM summary by IGN, optionally a named profile.", GetProfileParams);
    tool!(tools, "get_inventory_value", "Per-item sbc valuation of everything in a player's inventory/armor/ender chest/etc, sorted by value.", GetProfileParams);

    // knowledge
    tool!(tools, "search_wiki", "Search the SkyBlock wikis (Fandom + minecraft.wiki) for articles.", WikiSearchParams);
    tool!(tools, "get_wiki_article", "Fetch a specific wiki article's content by source+title, from a prior search_wiki result.", WikiArticleParams);

    tools
}
