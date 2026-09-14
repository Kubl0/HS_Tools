import type { RecipeNode } from "@/services/bindings";
import { RecipeTreeNode } from "./RecipeTreeNode";
import { describeRoute } from "./routeSource";

interface RecipeRootViewProps {
  node: RecipeNode;
  showCost: boolean;
  onNavigate: (itemId: string) => void;
  /** Fired when an ingredient is expanded, so the Recipes+Bazaar split view
   * (docs/SPEC.md §8 M3.5 Stage 2) can preview its live price without
   * navigating away from the tree. */
  onPreviewItem?: (itemId: string) => void;
}

/**
 * Three-state top-level recipe view (RECIPES_REBUILD.md §4):
 * - has a crafting route (≥1 route with a grid) -> the 3x3 grid, with a
 *   route picker across every route if there's more than one (delegated to
 *   RecipeTreeNode's `topLevel` mode).
 * - obtainable but not craftable (routes exist, none with a grid) -> a
 *   concrete source list.
 * - no known route at all -> an explicit message, never a blank panel.
 */
export function RecipeRootView({
  node,
  showCost,
  onNavigate,
  onPreviewItem,
}: RecipeRootViewProps) {
  const hasCraftingRoute = node.routes.some((r) => r.grid !== null);

  if (hasCraftingRoute) {
    return (
      <RecipeTreeNode
        node={node}
        count={1}
        showCost={showCost}
        onNavigate={onNavigate}
        onPreviewItem={onPreviewItem}
        defaultExpanded
        topLevel
      />
    );
  }

  if (node.routes.length > 0) {
    return <SourceListView node={node} onNavigate={onNavigate} />;
  }

  return (
    <div className="px-2 py-6 text-center text-xs text-muted-foreground">
      No known recipe — this item is obtained through gameplay.
    </div>
  );
}

function SourceListView({
  node,
  onNavigate,
}: {
  node: RecipeNode;
  onNavigate: (itemId: string) => void;
}) {
  return (
    <ul className="space-y-1.5">
      {node.routes.map((route, i) => (
        <li
          key={i}
          className="rounded border border-border/60 px-2 py-1.5 text-xs"
        >
          <div>{describeRoute(route, node.item_id)}</div>
          {route.ingredients.length > 0 && (
            <div className="mt-1 flex flex-wrap gap-1">
              {route.ingredients.map((ing, j) => (
                <button
                  key={j}
                  type="button"
                  onClick={() => onNavigate(ing.node.item_id)}
                  className="rounded bg-muted px-1.5 py-0.5 text-[10px] hover:underline"
                >
                  {ing.count}× {ing.node.name}
                </button>
              ))}
            </div>
          )}
        </li>
      ))}
    </ul>
  );
}
