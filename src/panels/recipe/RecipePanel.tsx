import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ArrowLeft } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { ScrollArea } from "@/components/ui/scroll-area";
import { formatAge } from "@/panels/bazaar/format";
import { BazaarDetailPane } from "@/panels/bazaar/BazaarDetailPane";
import { api } from "@/services/api";
import { useUiStore } from "@/store/uiStore";
import { RecipeRootView } from "./RecipeRootView";

const DEBOUNCE_MS = 200;
const SEARCH_LIMIT = 20;
/** How many recipe levels the tree shows before a node is marked `truncated`
 * and needs a click-through to go deeper. Comfortably covers most chains
 * (e.g. gear -> enchanted material -> raw ore) without over-fetching. */
const RECIPE_DEPTH = 6;

type Tab = "recipe" | "uses";

export function RecipePanel() {
  const [query, setQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [navStack, setNavStack] = useState<string[]>([]);
  const [tab, setTab] = useState<Tab>("recipe");
  const [showCost, setShowCost] = useState(true);
  /** Item currently previewed in the Bazaar split pane (docs/SPEC.md §8
   * M3.5 Stage 2) -- set by expanding an ingredient, not navigation. */
  const [previewItemId, setPreviewItemId] = useState<string | null>(null);

  const navTarget = useUiStore((s) => s.recipeNavTarget);
  const setNavTarget = useUiStore((s) => s.setRecipeNavTarget);

  useEffect(() => {
    if (navTarget) {
      setNavStack([navTarget.itemId]);
      setTab(navTarget.tab);
      setNavTarget(null);
    }
  }, [navTarget, setNavTarget]);

  useEffect(() => {
    const timeout = setTimeout(() => setDebouncedQuery(query), DEBOUNCE_MS);
    return () => clearTimeout(timeout);
  }, [query]);

  const currentItemId = navStack[navStack.length - 1] ?? null;

  useEffect(() => {
    setPreviewItemId(null);
  }, [currentItemId]);

  const { data: searchResults } = useQuery({
    queryKey: ["recipe-item-search", debouncedQuery],
    queryFn: () => api.searchRecipeItems(debouncedQuery, SEARCH_LIMIT),
    enabled: debouncedQuery.trim().length > 0,
  });

  const { data: recipeRoot, isLoading: recipeLoading } = useQuery({
    queryKey: ["recipe-tree", currentItemId],
    queryFn: () => api.getRecipeTree(currentItemId as string, RECIPE_DEPTH),
    enabled: tab === "recipe" && currentItemId !== null,
  });

  const { data: usedBy, isLoading: usesLoading } = useQuery({
    queryKey: ["recipe-uses", currentItemId],
    queryFn: () => api.getRecipeUses(currentItemId as string),
    enabled: tab === "uses" && currentItemId !== null,
  });

  function navigate(itemId: string) {
    setNavStack((stack) => [...stack, itemId]);
    setTab("recipe");
    setQuery("");
  }

  function goBack() {
    setNavStack((stack) => stack.slice(0, -1));
  }

  const currentName = recipeRoot?.name ?? currentItemId ?? "";

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center justify-between gap-2 border-b px-3 py-2">
        <span className="text-sm font-medium text-muted-foreground">
          Recipes
        </span>
        <label className="flex items-center gap-1.5 text-xs text-muted-foreground">
          <input
            type="checkbox"
            checked={showCost}
            onChange={(e) => setShowCost(e.target.checked)}
            className="size-3"
          />
          costs
        </label>
      </div>

      <div className="border-b p-2">
        <Input
          placeholder="Search items..."
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        {debouncedQuery.trim() && (
          <div className="mt-1 max-h-40 overflow-y-auto rounded border">
            {(searchResults ?? []).map((r) => (
              <button
                key={r.item_id}
                type="button"
                onClick={() => navigate(r.item_id)}
                className="block w-full truncate px-2 py-1 text-left text-xs hover:bg-muted"
              >
                {r.name}
              </button>
            ))}
            {searchResults?.length === 0 && (
              <div className="px-2 py-1 text-xs text-muted-foreground">
                No matching items
              </div>
            )}
          </div>
        )}
      </div>

      {!currentItemId && (
        <div className="flex flex-1 items-center justify-center px-4 text-center text-xs text-muted-foreground">
          Search for an item, or use the "recipe &lt;item&gt;" / "uses
          &lt;item&gt;" palette commands.
        </div>
      )}

      {currentItemId && (
        <>
          <div className="flex items-center gap-2 border-b px-2 py-1.5">
            <Button
              variant="ghost"
              size="icon-sm"
              disabled={navStack.length <= 1}
              onClick={goBack}
              aria-label="Back"
            >
              <ArrowLeft className="size-3.5" />
            </Button>
            <span className="truncate text-sm font-medium">{currentName}</span>
            {tab === "recipe" && recipeRoot?.data_age_seconds != null && (
              <Badge
                variant="outline"
                className="shrink-0 font-normal text-muted-foreground"
              >
                {formatAge(recipeRoot.data_age_seconds)}
              </Badge>
            )}
            <div className="ml-auto flex shrink-0 gap-1">
              <Button
                variant={tab === "recipe" ? "secondary" : "ghost"}
                size="sm"
                onClick={() => setTab("recipe")}
              >
                Recipe
              </Button>
              <Button
                variant={tab === "uses" ? "secondary" : "ghost"}
                size="sm"
                onClick={() => setTab("uses")}
              >
                Used in
              </Button>
            </div>
          </div>

          <ResizablePanelGroup orientation="horizontal" className="min-h-0 flex-1">
            <ResizablePanel id="recipe-tree" minSize="30">
              <ScrollArea className="h-full">
                <div className="p-2">
                  {tab === "recipe" && recipeLoading && (
                    <div className="text-xs text-muted-foreground">Loading...</div>
                  )}
                  {tab === "recipe" && !recipeLoading && recipeRoot === null && (
                    <div className="text-xs text-muted-foreground">
                      Unknown item.
                    </div>
                  )}
                  {tab === "recipe" && recipeRoot && (
                    <RecipeRootView
                      node={recipeRoot}
                      showCost={showCost}
                      onNavigate={navigate}
                      onPreviewItem={setPreviewItemId}
                    />
                  )}
                  {tab === "uses" && usesLoading && (
                    <div className="text-xs text-muted-foreground">Loading...</div>
                  )}
                  {tab === "uses" &&
                    !usesLoading &&
                    (usedBy?.length ?? 0) === 0 && (
                      <div className="text-xs text-muted-foreground">
                        Nothing in the recipe index uses this.
                      </div>
                    )}
                  {tab === "uses" && usedBy && usedBy.length > 0 && (
                    <ul className="space-y-0.5">
                      {usedBy.map((item) => (
                        <li key={item.item_id}>
                          <button
                            type="button"
                            onClick={() => navigate(item.item_id)}
                            className="flex w-full items-center gap-1.5 truncate rounded px-1.5 py-1 text-left text-xs hover:bg-muted"
                          >
                            <span className="truncate">{item.name}</span>
                            {item.tier && (
                              <Badge
                                variant="outline"
                                className="shrink-0 font-normal text-muted-foreground"
                              >
                                {item.tier}
                              </Badge>
                            )}
                          </button>
                        </li>
                      ))}
                    </ul>
                  )}
                </div>
              </ScrollArea>
            </ResizablePanel>
            {previewItemId && (
              <>
                <ResizableHandle withHandle />
                <ResizablePanel id="recipe-bazaar-detail" minSize="25">
                  <BazaarDetailPane productId={previewItemId} />
                </ResizablePanel>
              </>
            )}
          </ResizablePanelGroup>
        </>
      )}
    </div>
  );
}
