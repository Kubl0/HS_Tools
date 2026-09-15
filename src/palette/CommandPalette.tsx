import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CalendarClock,
  Globe,
  Package2,
  Search as SearchIcon,
  Settings,
  Timer as TimerIcon,
} from "lucide-react";
import {
  Command,
  CommandDialog,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import { EXTERNAL_TOOLS } from "@/panels/external/externalTools";
import { parseLeadingDuration } from "@/panels/timers/parseDuration";
import { formatDuration } from "@/panels/forge/format";
import { api } from "@/services/api";
import { useUiStore } from "@/store/uiStore";

// Flattened once per module load, not per render -- fine since
// EXTERNAL_TOOLS is a static config array, not derived from any state.
const EXTERNAL_TOOL_ROUTES = EXTERNAL_TOOLS.flatMap((tool) =>
  tool.routes.map((route) => ({ ...route, panelId: tool.id, toolTitle: tool.title })),
);

const BAZAAR_PREFIX = /^bz(?:\s+(.*))?$/i;
const AH_PREFIX = /^ah(?:\s+(.*))?$/i;
const RECIPE_PREFIX = /^recipe(?:\s+(.*))?$/i;
const USES_PREFIX = /^uses(?:\s+(.*))?$/i;
const FORGE_PREFIX = /^forge(?:\s+(.*))?$/i;
const WIKI_PREFIX = /^wiki(?:\s+(.*))?$/i;
const TIMER_PREFIX = /^timer\s+(.+)$/i;
const VALUE_PREFIX = /^value(?:\s+(.*))?$/i;
const INV_PREFIX = /^inv\s+(.+)$/i;
const BAZAAR_PALETTE_LIMIT = 20;
const AH_PALETTE_LIMIT = 20;
// search_active_bins sorts fuzzy matches by price ascending *before*
// truncating to this limit, not by match relevance -- a low fetch limit lets
// cheap, loosely-matched noise crowd out an expensive, exactly-matched item
// (confirmed live: "ah hyperion" at limit 100 missed the actual Hyperion
// listings). 300 matches the main panel's own browse limit and gives
// dedup-by-item_id enough raw material to still surface them.
const AH_PALETTE_FETCH_LIMIT = 300;
const RECIPE_PALETTE_LIMIT = 20;
const FORGE_PALETTE_LIMIT = 20;
const WIKI_PALETTE_LIMIT = 10;
const VALUE_PALETTE_LIMIT = 20;
// Unlike bazaar/recipe/forge, a wiki search is a live request to an
// external site rather than a local DB lookup -- debounce it so typing
// doesn't fire a request per keystroke.
const WIKI_DEBOUNCE_MS = 250;

export function CommandPalette() {
  const queryClient = useQueryClient();
  const [search, setSearch] = useState("");
  const paletteOpen = useUiStore((s) => s.paletteOpen);
  const setPaletteOpen = useUiStore((s) => s.setPaletteOpen);
  const setSettingsOpen = useUiStore((s) => s.setSettingsOpen);
  const setActiveSectionId = useUiStore((s) => s.setActiveSectionId);
  const setSelectedBazaarProductId = useUiStore((s) => s.setSelectedBazaarProductId);
  const setRecipeNavTarget = useUiStore((s) => s.setRecipeNavTarget);
  const setForgeNavTarget = useUiStore((s) => s.setForgeNavTarget);
  const setWikiNavTarget = useUiStore((s) => s.setWikiNavTarget);
  const setExternalToolNavTarget = useUiStore((s) => s.setExternalToolNavTarget);
  const bumpTimersFocus = useUiStore((s) => s.bumpTimersFocus);
  const setInspectorNavTarget = useUiStore((s) => s.setInspectorNavTarget);
  const setInventoryValueNavTarget = useUiStore((s) => s.setInventoryValueNavTarget);
  const setSelectedAuctionItemId = useUiStore((s) => s.setSelectedAuctionItemId);

  const bazaarQuery = search.match(BAZAAR_PREFIX)?.[1] ?? null;
  const inBazaarMode = bazaarQuery !== null;

  const ahQuery = search.match(AH_PREFIX)?.[1] ?? null;
  const inAhMode = ahQuery !== null;

  const recipeQuery = search.match(RECIPE_PREFIX)?.[1] ?? null;
  const usesQuery = search.match(USES_PREFIX)?.[1] ?? null;
  const inRecipeMode = recipeQuery !== null;
  const inUsesMode = usesQuery !== null;
  const recipeItemQuery = recipeQuery ?? usesQuery;

  const forgeQuery = search.match(FORGE_PREFIX)?.[1] ?? null;
  const inForgeMode = forgeQuery !== null;

  const valueQuery = search.match(VALUE_PREFIX)?.[1] ?? null;
  const inValueMode = valueQuery !== null;

  const invIgn = search.match(INV_PREFIX)?.[1] ?? null;
  const inInvMode = invIgn !== null;

  const wikiQuery = search.match(WIKI_PREFIX)?.[1] ?? null;
  const inWikiMode = wikiQuery !== null;
  const [debouncedWikiQuery, setDebouncedWikiQuery] = useState<string | null>(null);
  useEffect(() => {
    const timeout = setTimeout(() => setDebouncedWikiQuery(wikiQuery), WIKI_DEBOUNCE_MS);
    return () => clearTimeout(timeout);
  }, [wikiQuery]);

  const timerSpec = search.match(TIMER_PREFIX)?.[1] ?? null;
  const parsedTimer = timerSpec !== null ? parseLeadingDuration(timerSpec) : null;
  const inTimerMode = timerSpec !== null;

  const inSpecialMode =
    inBazaarMode ||
    inAhMode ||
    inRecipeMode ||
    inUsesMode ||
    inForgeMode ||
    inWikiMode ||
    inTimerMode ||
    inValueMode ||
    inInvMode;

  const { data: bazaarResults } = useQuery({
    queryKey: ["palette-bazaar-search", bazaarQuery],
    queryFn: () => api.searchBazaar(bazaarQuery ?? "", BAZAAR_PALETTE_LIMIT),
    enabled: inBazaarMode,
  });

  const { data: ahBinResults } = useQuery({
    queryKey: ["palette-ah-search", ahQuery],
    queryFn: () => api.searchActiveBins(ahQuery ?? "", AH_PALETTE_FETCH_LIMIT),
    enabled: inAhMode,
  });
  // One row per item, not per listing -- a popular item can have dozens of
  // active bins (reforges/star upgrades share the same item_id despite
  // very different display names, e.g. "Hyperion" vs "Fabled Hyperion
  // ✪✪✪✪✪➎"), and the palette is for jumping to an item's AH view, not
  // picking a specific listing. Keeps the *first* match per item_id, not
  // the last -- results arrive price-sorted ascending, so that's the
  // cheapest listing, which is consistently the plain, undecorated name
  // rather than whichever reforge/star variant happened to sort last.
  const dedupedAhResults = new Map<string, NonNullable<typeof ahBinResults>[number]>();
  for (const r of ahBinResults ?? []) {
    if (!dedupedAhResults.has(r.item_id)) dedupedAhResults.set(r.item_id, r);
  }
  const ahResults = Array.from(dedupedAhResults.values()).slice(0, AH_PALETTE_LIMIT);

  // `value <item>` reuses the same NEU-REPO item search `recipe <item>`
  // does -- a "clean" base item to inspect, not a specific real instance.
  const { data: valueItemResults } = useQuery({
    queryKey: ["palette-value-item-search", valueQuery],
    queryFn: () => api.searchRecipeItems(valueQuery ?? "", VALUE_PALETTE_LIMIT),
    enabled: inValueMode,
  });

  const { data: recipeItemResults } = useQuery({
    queryKey: ["palette-recipe-item-search", recipeItemQuery],
    queryFn: () => api.searchRecipeItems(recipeItemQuery ?? "", RECIPE_PALETTE_LIMIT),
    enabled: inRecipeMode || inUsesMode,
  });

  // Forge recipes are a small, mostly-static list (~120 rows) -- one cached
  // fetch, filtered client-side, rather than a dedicated backend search
  // command for what's a light substring match.
  const { data: forgeRecipes } = useQuery({
    queryKey: ["forge-recipes"],
    queryFn: api.listForgeRecipes,
    enabled: inForgeMode,
    staleTime: 5 * 60_000,
  });

  const forgeResults = (forgeRecipes ?? [])
    .filter((r) => r.output_name.toLowerCase().includes((forgeQuery ?? "").toLowerCase()))
    .slice(0, FORGE_PALETTE_LIMIT);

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
          placeholder="Type a command, 'bz <item>', 'ah <item>', 'recipe <item>', 'forge <item>', 'wiki <query>', 'value <item>', 'inv <ign>', or 'timer 45m <label>'..."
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
              <CommandItem
                value="timers"
                onSelect={() =>
                  runCommand(() => {
                    setActiveSectionId("timers");
                    bumpTimersFocus();
                  })
                }
              >
                <TimerIcon />
                <span>Timers</span>
              </CommandItem>
              <CommandItem
                value="events"
                onSelect={() =>
                  runCommand(() => {
                    setActiveSectionId("timers");
                    bumpTimersFocus();
                  })
                }
              >
                <CalendarClock />
                <span>Upcoming events</span>
              </CommandItem>
            </CommandGroup>
          )}
          {!inSpecialMode && (
            <CommandGroup heading="External Tools">
              {EXTERNAL_TOOL_ROUTES.map((route) => (
                <CommandItem
                  key={`${route.panelId}:${route.command}`}
                  value={route.command}
                  onSelect={() =>
                    runCommand(() => {
                      setActiveSectionId(route.panelId);
                      setExternalToolNavTarget({ panelId: route.panelId, url: route.url });
                    })
                  }
                >
                  <Globe />
                  <span>{route.label}</span>
                  <span className="ml-auto shrink-0 text-xs text-muted-foreground">
                    {route.toolTitle}
                  </span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
          {inBazaarMode && (
            <CommandGroup heading="Bazaar">
              {(bazaarResults ?? []).map((r) => (
                <CommandItem
                  key={r.product_id}
                  value={r.product_id}
                  onSelect={() =>
                    runCommand(() => {
                      setActiveSectionId("bazaar");
                      setSelectedBazaarProductId(r.product_id);
                    })
                  }
                >
                  <span>{r.name}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
          {inAhMode && (
            <CommandGroup heading="Auction House">
              {ahResults.map((r) => (
                <CommandItem
                  key={r.item_id}
                  value={r.item_id}
                  onSelect={() =>
                    runCommand(() => {
                      setActiveSectionId("auctionHouse");
                      setSelectedAuctionItemId(r.item_id);
                    })
                  }
                >
                  <span>{r.item_name}</span>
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
                    runCommand(() => {
                      setActiveSectionId("recipe");
                      setRecipeNavTarget({
                        itemId: r.item_id,
                        tab: inUsesMode ? "uses" : "recipe",
                      });
                    })
                  }
                >
                  <span>{r.name}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
          {inForgeMode && (
            <CommandGroup heading="Forge">
              {forgeResults.map((r) => (
                <CommandItem
                  key={r.id}
                  value={r.id}
                  onSelect={() =>
                    runCommand(() => {
                      setActiveSectionId("forge");
                      setForgeNavTarget(r.id);
                    })
                  }
                >
                  <span>{r.output_name}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
          {inValueMode && (
            <CommandGroup heading="Value">
              {(valueItemResults ?? []).map((r) => (
                <CommandItem
                  key={r.item_id}
                  value={r.item_id}
                  onSelect={() =>
                    runCommand(() => {
                      setActiveSectionId("inspector");
                      setInspectorNavTarget({ itemId: r.item_id });
                    })
                  }
                >
                  <SearchIcon />
                  <span>{r.name}</span>
                </CommandItem>
              ))}
            </CommandGroup>
          )}
          {inInvMode && (
            <CommandGroup heading="Inventory Value">
              <CommandItem
                value={`inventory-value:${invIgn}`}
                onSelect={() =>
                  runCommand(() => {
                    setActiveSectionId("inventoryValue");
                    setInventoryValueNavTarget((invIgn ?? "").trim());
                  })
                }
              >
                <Package2 />
                <span>View inventory value for &quot;{invIgn}&quot;</span>
              </CommandItem>
            </CommandGroup>
          )}
          {inTimerMode && (
            <CommandGroup heading="Timer">
              {parsedTimer && parsedTimer.rest ? (
                <CommandItem
                  value={`start-timer:${timerSpec}`}
                  onSelect={() =>
                    runCommand(() => {
                      setActiveSectionId("timers");
                      api
                        .createTimer(parsedTimer.rest, parsedTimer.seconds, null, null, true)
                        .then(() => queryClient.invalidateQueries({ queryKey: ["timers"] }));
                    })
                  }
                >
                  <TimerIcon />
                  <span>
                    Start timer: {parsedTimer.rest} ({formatDuration(parsedTimer.seconds)})
                  </span>
                </CommandItem>
              ) : (
                <div className="px-2 py-1.5 text-sm text-muted-foreground">
                  {'Type a duration and a label, e.g. "timer 45m cookie".'}
                </div>
              )}
            </CommandGroup>
          )}
          {inWikiMode && (
            <CommandGroup heading="Wiki">
              {(wikiResults ?? []).map((r) => (
                <CommandItem
                  key={`${r.source}:${r.title}`}
                  value={`${r.source}:${r.title}`}
                  onSelect={() =>
                    runCommand(() => {
                      setActiveSectionId("wiki");
                      setWikiNavTarget({ source: r.source, title: r.title });
                    })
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
