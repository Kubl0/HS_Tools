import { useState } from "react";
import { ChevronDown, ChevronRight, RotateCcw } from "lucide-react";
import { cn } from "cn";
import { Badge } from "@/components/ui/badge";
import { formatPrice } from "@/panels/bazaar/format";
import type { RecipeNode } from "@/services/bindings";
import { CraftingGridView } from "./CraftingGridView";
import { RECIPE_SOURCE_LABEL, describeRoute, sourceLabel } from "./routeSource";

const COST_SOURCE_LABEL: Record<RecipeNode["cost_source"], string> = {
  bazaar: "Bazaar instant-buy price",
  bin: "Lowest active auction BIN",
  sale_median: "Median clearing price from sales in the last 7 days",
  npc: "This item's own cheapest NPC shop price",
  recipe: "Cheapest of its own recipe routes",
  coins: "Flat coin cost",
  unknown:
    "No bazaar listing, BIN, sale history, NPC price, or priceable recipe",
};

function CostBadge({ node }: { node: RecipeNode }) {
  if (node.unit_cost === null) {
    return (
      <Badge
        variant="outline"
        className="font-normal text-muted-foreground"
        title={COST_SOURCE_LABEL.unknown}
      >
        no data
      </Badge>
    );
  }
  return (
    <Badge
      variant="outline"
      className="font-normal"
      title={COST_SOURCE_LABEL[node.cost_source]}
    >
      {formatPrice(node.unit_cost)}
    </Badge>
  );
}

function routeUnitCost(route: RecipeNode["routes"][number]): number | null {
  if (route.total_cost === null) return null;
  return route.total_cost / Math.max(route.output_count, 1);
}

interface RecipeTreeNodeProps {
  node: RecipeNode;
  count: number;
  showCost: boolean;
  onNavigate: (itemId: string) => void;
  /** Fired when this node is expanded, so the Recipes+Bazaar split view
   * (docs/SPEC.md §8 M3.5 Stage 2) can preview its live price. Threaded
   * down to recursive children and CraftingGridView so expanding at any
   * depth previews that ingredient. */
  onPreviewItem?: (itemId: string) => void;
  defaultExpanded?: boolean;
  /**
   * True only for the single root invocation from RecipePanel. A top-level
   * node whose selected route is a crafting recipe renders that route as a
   * literal 3x3 crafting grid instead of the linear ingredient list — but
   * only at this level. Recursive calls (grid cells included) never pass
   * this, so nested crafting recipes still show as the regular tree.
   */
  topLevel?: boolean;
}

export function RecipeTreeNode({
  node,
  count,
  showCost,
  onNavigate,
  onPreviewItem,
  defaultExpanded = false,
  topLevel = false,
}: RecipeTreeNodeProps) {
  const [expanded, setExpanded] = useState(defaultExpanded);
  // Default to the first route with a grid, if any exists — a crafting
  // route may not be the cheapest (a bazaar/NPC buy can undercut it), but
  // per RECIPES_REBUILD.md §4 an item with a known crafting route should
  // still open on its grid, not silently fall back to the plain list.
  const [routeIndex, setRouteIndex] = useState(() => {
    const gridIndex = node.routes.findIndex((r) => r.grid !== null);
    return gridIndex !== -1 ? gridIndex : 0;
  });
  const hasChildren = node.routes.length > 0;
  const route = node.routes[routeIndex] ?? null;

  return (
    <div className="text-xs">
      <div className="flex items-center gap-1.5 py-0.5">
        <button
          type="button"
          onClick={() => {
            if (!hasChildren) return;
            setExpanded((e) => {
              const next = !e;
              if (next) onPreviewItem?.(node.item_id);
              return next;
            });
          }}
          className={cn(
            "flex size-4 shrink-0 items-center justify-center text-muted-foreground",
            !hasChildren && "invisible",
          )}
          aria-label={expanded ? "Collapse" : "Expand"}
        >
          {expanded ? (
            <ChevronDown className="size-3" />
          ) : (
            <ChevronRight className="size-3" />
          )}
        </button>
        <span className="shrink-0 text-muted-foreground tabular-nums">
          {count}×
        </span>
        <button
          type="button"
          onClick={() => onNavigate(node.item_id)}
          className="truncate text-left font-medium hover:underline"
          title={node.item_id}
        >
          {node.name}
        </button>
        {node.is_cycle && (
          <Badge
            variant="outline"
            className="shrink-0 gap-1 font-normal text-amber-600 dark:text-amber-400"
            title="This item already appears further up its own recipe chain — expansion stops here."
          >
            <RotateCcw className="size-3" /> cycle
          </Badge>
        )}
        {node.truncated && (
          <Badge
            variant="outline"
            className="shrink-0 font-normal text-muted-foreground"
            title="Has its own recipe, not expanded further at this depth — click the name to see it."
          >
            more…
          </Badge>
        )}
        {showCost && <CostBadge node={node} />}
      </div>
      {expanded && hasChildren && route && (
        <div className="ml-4 border-l border-border/50 pl-2">
          {node.routes.length > 1 && (
            <div className="mb-1 flex flex-wrap gap-1">
              {node.routes.map((r, i) => {
                const unitCost = routeUnitCost(r);
                const src = sourceLabel(r, node.item_id);
                const label = src
                  ? `${RECIPE_SOURCE_LABEL[r.source_type]} — ${src}`
                  : RECIPE_SOURCE_LABEL[r.source_type];
                return (
                  <button
                    key={i}
                    type="button"
                    onClick={() => setRouteIndex(i)}
                    title={describeRoute(r, node.item_id)}
                    className={cn(
                      "rounded border px-1.5 py-0.5 text-[10px]",
                      i === routeIndex
                        ? "border-primary bg-primary/10 text-foreground"
                        : "border-border text-muted-foreground hover:text-foreground",
                    )}
                  >
                    {label} ·{" "}
                    {unitCost !== null
                      ? `${formatPrice(unitCost)}/ea`
                      : "no data"}
                  </button>
                );
              })}
            </div>
          )}
          {topLevel && route.grid !== null ? (
            <CraftingGridView
              route={route}
              showCost={showCost}
              onNavigate={onNavigate}
              onPreviewItem={onPreviewItem}
            />
          ) : route.ingredients.length > 0 ? (
            route.ingredients.map((ing, i) => (
              <RecipeTreeNode
                key={`${ing.node.item_id}-${i}`}
                node={ing.node}
                count={ing.count}
                showCost={showCost}
                onNavigate={onNavigate}
                onPreviewItem={onPreviewItem}
              />
            ))
          ) : (
            // No ingredients to recurse into (a pure-coin npc_shop buy, a
            // mob drop) — say what the route actually is rather than
            // rendering nothing under an expanded row.
            <div className="py-0.5 text-muted-foreground">
              {describeRoute(route, node.item_id)}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
