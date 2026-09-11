import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Settings } from "lucide-react";
import {
  Command,
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import { api } from "@/services/api";
import { useUiStore } from "@/store/uiStore";

const BAZAAR_PREFIX = /^bz(?:\s+(.*))?$/i;
const RECIPE_PREFIX = /^recipe(?:\s+(.*))?$/i;
const USES_PREFIX = /^uses(?:\s+(.*))?$/i;
const WIKI_PREFIX = /^wiki(?:\s+(.*))?$/i;
const BAZAAR_PALETTE_LIMIT = 20;
const RECIPE_PALETTE_LIMIT = 20;
const WIKI_PALETTE_LIMIT = 10;
// Unlike bazaar/recipe, a wiki search is a live request to an external site
// rather than a local DB lookup -- debounce it so typing doesn't fire a
// request per keystroke.
const WIKI_DEBOUNCE_MS = 250;

export function CommandPalette() {
  const [search, setSearch] = useState("");
  const paletteOpen = useUiStore((s) => s.paletteOpen);
  const setPaletteOpen = useUiStore((s) => s.setPaletteOpen);
  const setSettingsOpen = useUiStore((s) => s.setSettingsOpen);
  const setSelectedBazaarProductId = useUiStore((s) => s.setSelectedBazaarProductId);
  const setRecipeNavTarget = useUiStore((s) => s.setRecipeNavTarget);
  const setWikiNavTarget = useUiStore((s) => s.setWikiNavTarget);

  const bazaarQuery = search.match(BAZAAR_PREFIX)?.[1] ?? null;
  const inBazaarMode = bazaarQuery !== null;

  const recipeQuery = search.match(RECIPE_PREFIX)?.[1] ?? null;
  const usesQuery = search.match(USES_PREFIX)?.[1] ?? null;
  const inRecipeMode = recipeQuery !== null;
  const inUsesMode = usesQuery !== null;
  const recipeItemQuery = recipeQuery ?? usesQuery;

  const wikiQuery = search.match(WIKI_PREFIX)?.[1] ?? null;
  const inWikiMode = wikiQuery !== null;
  const [debouncedWikiQuery, setDebouncedWikiQuery] = useState<string | null>(null);
  useEffect(() => {
    const timeout = setTimeout(() => setDebouncedWikiQuery(wikiQuery), WIKI_DEBOUNCE_MS);
    return () => clearTimeout(timeout);
  }, [wikiQuery]);

  const inSpecialMode = inBazaarMode || inRecipeMode || inUsesMode || inWikiMode;

  const { data: bazaarResults } = useQuery({
    queryKey: ["palette-bazaar-search", bazaarQuery],
    queryFn: () => api.searchBazaar(bazaarQuery ?? "", BAZAAR_PALETTE_LIMIT),
    enabled: inBazaarMode,
  });

  const { data: recipeItemResults } = useQuery({
    queryKey: ["palette-recipe-item-search", recipeItemQuery],
    queryFn: () => api.searchRecipeItems(recipeItemQuery ?? "", RECIPE_PALETTE_LIMIT),
    enabled: inRecipeMode || inUsesMode,
  });

  const { data: wikiResults } = useQuery({
    queryKey: ["palette-wiki-search", debouncedWikiQuery],
    queryFn: () => api.searchWiki(debouncedWikiQuery ?? "", WIKI_PALETTE_LIMIT),
    enabled: inWikiMode && (debouncedWikiQuery ?? "").trim().length > 0,
  });

  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      if (e.key === "k" && (e.metaKey || e.ctrlKey)) {
        e.preventDefault();
        setPaletteOpen(!paletteOpen);
      }
    }
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [paletteOpen, setPaletteOpen]);

  useEffect(() => {
    if (!paletteOpen) setSearch("");
  }, [paletteOpen]);

  function runCommand(action: () => void) {
    setPaletteOpen(false);
    action();
  }

  return (
    <CommandDialog open={paletteOpen} onOpenChange={setPaletteOpen}>
      <Command shouldFilter={!inSpecialMode}>
        <CommandInput
          placeholder="Type a command, 'bz <item>', 'recipe <item>', 'uses <item>', or 'wiki <query>'..."
          value={search}
          onValueChange={setSearch}
        />
        <CommandList>
          <CommandEmpty>No results found.</CommandEmpty>
          {!inSpecialMode && (
            <CommandGroup heading="General">
              <CommandItem onSelect={() => runCommand(() => setSettingsOpen(true))}>
                <Settings />
                <span>Settings</span>
              </CommandItem>
            </CommandGroup>
          )}
          {inBazaarMode && (
            <CommandGroup heading="Bazaar">
              {(bazaarResults ?? []).map((r) => (
                <CommandItem
                  key={r.product_id}
                  value={r.product_id}
                  onSelect={() => runCommand(() => setSelectedBazaarProductId(r.product_id))}
                >
                  <span>{r.name}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
          {(inRecipeMode || inUsesMode) && (
            <CommandGroup heading={inUsesMode ? "Used in" : "Recipe"}>
              {(recipeItemResults ?? []).map((r) => (
                <CommandItem
                  key={r.item_id}
                  value={r.item_id}
                  onSelect={() =>
                    runCommand(() =>
                      setRecipeNavTarget({ itemId: r.item_id, tab: inUsesMode ? "uses" : "recipe" })
                    )
                  }
                >
                  <span>{r.name}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
          {inWikiMode && (
            <CommandGroup heading="Wiki">
              {(wikiResults ?? []).map((r) => (
                <CommandItem
                  key={`${r.source}:${r.title}`}
                  value={`${r.source}:${r.title}`}
                  onSelect={() =>
                    runCommand(() => setWikiNavTarget({ source: r.source, title: r.title }))
                  }
                >
                  <span className="truncate">{r.title}</span>
                  <span className="ml-auto shrink-0 text-xs text-muted-foreground">
                    {r.source_label}
                  </span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
        </CommandList>
      </Command>
    </CommandDialog>
  );
}
