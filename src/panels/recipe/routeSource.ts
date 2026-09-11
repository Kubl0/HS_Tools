import { formatCount } from "@/panels/bazaar/format";
import type { RecipeRoute, RecipeSource } from "@/services/bindings";

export const RECIPE_SOURCE_LABEL: Record<RecipeSource, string> = {
  crafting: "Crafting",
  forge: "Forge",
  trade: "Trade",
  npc_shop: "NPC Shop",
  // The wire format is the enum's derived serde name ("kat_grade"), not the
  // DB-internal `RecipeSource::as_str()` spelling ("katgrade") — those two
  // diverge for this variant specifically (Rust's snake_case rename splits
  // `KatGrade` on the case boundary).
  kat_grade: "Kat",
  drop: "Drop",
};

/** `"FARM_MERCHANT_NPC"` -> `"Farm Merchant"`, `"ICE_WALKER_MONSTER"` -> `"Ice Walker"`. */
function humanizeSourceFile(sourceFile: string): string {
  return sourceFile
    .replace(/_NPC$/i, "")
    .replace(/_MONSTER$/i, "")
    .split("_")
    .filter(Boolean)
    .map((word) => word.charAt(0).toUpperCase() + word.slice(1).toLowerCase())
    .join(" ");
}

/**
 * Provenance name for a route, or `null` when it isn't worth showing — a
 * route sourced from the item's own file is the "obvious" case
 * (RECIPES_REBUILD.md §4: show `source_file` "on non-obvious routes").
 */
export function sourceLabel(route: RecipeRoute, itemId: string): string | null {
  if (!route.source_file || route.source_file === itemId) return null;
  return humanizeSourceFile(route.source_file);
}

export function formatDuration(seconds: number): string {
  const totalSeconds = Math.max(seconds, 0);
  const h = Math.floor(totalSeconds / 3600);
  const m = Math.round((totalSeconds % 3600) / 60);
  if (h > 0 && m > 0) return `${h}h ${m}m`;
  if (h > 0) return `${h}h`;
  if (m > 0) return `${m}m`;
  return `${totalSeconds}s`;
}

/**
 * One human-readable line describing how to obtain an item via this route —
 * RECIPES_REBUILD.md §4's "Buy from Farm Merchant — 7 coins" / "Forge —
 * 20h" / "Drop from Glacite Walker (0.5%)" contract. Item-cost ingredients
 * (trade/npc_shop routes priced in items rather than coins) are left for the
 * caller to render as a separate ingredient list rather than folded into
 * this string.
 */
export function describeRoute(route: RecipeRoute, itemId: string): string {
  const src = sourceLabel(route, itemId);
  const coinPrice =
    route.total_cost !== null ? `${formatCount(route.total_cost)} coins` : null;
  const hasItemCost = route.ingredients.length > 0;

  switch (route.source_type) {
    case "npc_shop":
      return `Buy${src ? ` from ${src}` : ""}${coinPrice ? ` — ${coinPrice}` : hasItemCost ? "" : " — cost unknown"}`;
    case "trade":
      return `Trade${src ? ` with ${src}` : ""}${coinPrice ? ` — ${coinPrice}` : hasItemCost ? "" : " — cost unknown"}`;
    case "forge":
      return `Forge${src ? ` (${src})` : ""} — ${route.duration_secs !== null ? formatDuration(route.duration_secs) : "duration unknown"}`;
    case "kat_grade":
      return `Kat upgrade${src ? ` (${src})` : ""} — ${route.duration_secs !== null ? formatDuration(route.duration_secs) : "duration unknown"}`;
    case "drop":
      return `Drop from ${src ?? "unknown source"}${route.drop_chance ? ` (${route.drop_chance})` : ""}`;
    case "crafting":
      return `Crafting${src ? ` (${src})` : ""}`;
  }
}
