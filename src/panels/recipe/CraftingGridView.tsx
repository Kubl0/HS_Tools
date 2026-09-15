import { useState } from "react";
import { ChevronDown, ChevronUp, RotateCcw } from "lucide-react";
import { cn } from "cn";
import { formatPrice } from "@/panels/bazaar/format";
import { iconSrc } from "@/lib/iconSrc";
import type { RecipeIngredient, RecipeRoute } from "@/services/bindings";
import { RecipeTreeNode } from "./RecipeTreeNode";

interface CraftingGridViewProps {
  route: RecipeRoute;
  showCost: boolean;
  onNavigate: (itemId: string) => void;
  /** Fired when a cell is expanded, so the Recipes+Bazaar split view
   * (docs/SPEC.md §8 M3.5 Stage 2) can preview its live price. */
  onPreviewItem?: (itemId: string) => void;
}

const GRID_CELL_COUNT = 9;

interface GridCellProps {
  ingredient: RecipeIngredient | null;
  showCost: boolean;
  isExpanded: boolean;
  onToggleExpand: () => void;
  onNavigate: (itemId: string) => void;
}

/** One crafting-grid slot, styled after a Minecraft inventory slot: icon
 * fills the cell, count and cost sit in corner chips, the name only shows
 * on hover (title) rather than as inline text — there isn't room for both
 * an icon and a name label in a slot this small, and the icon is the part
 * a player actually recognizes at a glance. */
function GridCell({
  ingredient,
  showCost,
  isExpanded,
  onToggleExpand,
  onNavigate,
}: GridCellProps) {
  if (!ingredient) {
    return (
      <div className="aspect-square rounded-sm border border-dashed border-border/25" />
    );
  }

  const { node, count } = ingredient;
  const hasChildren = node.routes.length > 0;
  const icon = iconSrc(node.icon_path);
  const costLabel = node.unit_cost !== null ? formatPrice(node.unit_cost) : "—";

  return (
    <div
      className={cn(
        "group relative aspect-square rounded-sm border bg-muted/20",
        isExpanded ? "border-primary" : "border-border/70",
      )}
    >
      <button
        type="button"
        onClick={() => onNavigate(node.item_id)}
        className="flex size-full items-center justify-center p-2"
        title={node.tier ? `${node.name} (${node.tier})` : node.name}
      >
        {icon ? (
          <img
            src={icon}
            alt=""
            className="size-full object-contain [image-rendering:pixelated]"
          />
        ) : (
          <span className="line-clamp-3 text-center text-[9px] leading-tight text-muted-foreground">
            {node.name}
          </span>
        )}
      </button>

      <span className="pointer-events-none absolute bottom-0.5 right-0.5 rounded-sm bg-background/85 px-1 text-[10px] leading-tight tabular-nums text-foreground">
        {count}×
      </span>

      {showCost && (
        <span className="pointer-events-none absolute bottom-0.5 left-0.5 max-w-[70%] truncate rounded-sm bg-background/85 px-1 text-[9px] leading-tight text-muted-foreground">
          {costLabel}
        </span>
      )}

      {node.is_cycle && (
        <RotateCcw
          className="absolute left-0.5 top-0.5 size-3 text-amber-600 dark:text-amber-400"
          aria-label="Recipe cycle"
        />
      )}

      {hasChildren && (
        <button
          type="button"
          onClick={onToggleExpand}
          className="absolute right-0.5 top-0.5 flex size-3.5 items-center justify-center rounded-sm bg-background/85 text-muted-foreground opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
          aria-label={isExpanded ? "Collapse" : "Expand"}
        >
          {isExpanded ? (
            <ChevronUp className="size-3" />
          ) : (
            <ChevronDown className="size-3" />
          )}
        </button>
      )}
    </div>
  );
}

/**
 * Renders a crafting route as the literal 3x3 crafting-grid it represents —
 * index order A1,A2,A3,B1,B2,B3,C1,C2,C3, matching `recipe::CRAFTING_GRID_SLOTS`
 * on the Rust side. Empty cells render empty.
 *
 * Only ever shown for the currently-focused item's own top-level crafting
 * route (see the `topLevel` prop on `RecipeTreeNode`) — nested ingredients
 * always fall back to the linear tree, even when their own recipe is also
 * type "crafting". A multi-step ingredient's own recipe expands as that
 * linear tree in a panel below the grid, rather than growing its cell —
 * a slot stays a slot, the way a Minecraft inventory doesn't resize itself
 * when you inspect one item in it.
 */
export function CraftingGridView({
  route,
  showCost,
  onNavigate,
  onPreviewItem,
}: CraftingGridViewProps) {
  const [expandedCell, setExpandedCell] = useState<number | null>(null);
  const grid = route.grid ?? [];
  const expandedIngredient =
    expandedCell !== null
      ? route.ingredients[grid[expandedCell] ?? -1]
      : undefined;

  return (
    <div>
      {/* Fixed-size columns (not the default 1fr stretch) so slots stay
       * Minecraft-inventory-sized regardless of how wide the pane is --
       * a crafting grid doesn't grow with the window. 4.9rem is 56px
       * (the M3.5-follow-up size) scaled up ~40%, per docs/POST_M4_FIXES.md
       * §4 -- cells were reported too small to comfortably read icons at
       * the old size. */}
      <div className="inline-grid grid-cols-[repeat(3,4.9rem)] gap-1">
        {Array.from({ length: GRID_CELL_COUNT }, (_, cellIndex) => {
          const ingredientIndex = grid[cellIndex] ?? null;
          const ingredient =
            ingredientIndex !== null
              ? route.ingredients[ingredientIndex]
              : null;
          return (
            <GridCell
              key={cellIndex}
              ingredient={ingredient}
              showCost={showCost}
              isExpanded={expandedCell === cellIndex}
              onToggleExpand={() => {
                const next = expandedCell === cellIndex ? null : cellIndex;
                // Calling onPreviewItem (which sets state in the parent
                // RecipePanel) from inside setExpandedCell's updater used to
                // trigger React's "Cannot update a component while
                // rendering a different component" warning -- updaters can
                // run during render, so a cross-component setState inside
                // one is never safe. Plain sequential calls in this click
                // handler avoid that entirely.
                if (next !== null && ingredient) {
                  onPreviewItem?.(ingredient.node.item_id);
                }
                setExpandedCell(next);
              }}
              onNavigate={onNavigate}
            />
          );
        })}
      </div>
      {expandedIngredient && (
        <div className="mt-2 border-l border-border/50 pl-2">
          <RecipeTreeNode
            node={expandedIngredient.node}
            count={expandedIngredient.count}
            showCost={showCost}
            onNavigate={onNavigate}
            onPreviewItem={onPreviewItem}
            defaultExpanded
          />
        </div>
      )}
    </div>
  );
}
