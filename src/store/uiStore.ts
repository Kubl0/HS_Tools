import { create } from "zustand";

interface UiState {
  paletteOpen: boolean;
  setPaletteOpen: (open: boolean) => void;
  settingsOpen: boolean;
  setSettingsOpen: (open: boolean) => void;
  /** Which sidebar section fills the window (docs/SPEC.md M3.5 Stage 2).
   * Not persisted -- every launch starts on Bazaar. */
  activeSectionId: string;
  setActiveSectionId: (sectionId: string) => void;
  /** Set by the `bz <item>` palette command; the bazaar panel reflects it. */
  selectedBazaarProductId: string | null;
  setSelectedBazaarProductId: (productId: string | null) => void;
  /** Set by the `recipe <item>` / `uses <item>` palette commands. */
  recipeNavTarget: RecipeNavTarget | null;
  setRecipeNavTarget: (target: RecipeNavTarget | null) => void;
  /** Set by the `forge <item>` palette command; the Forge panel scrolls to
   * and highlights it. `forge` with no item just opens the panel. */
  forgeNavTarget: string | null;
  setForgeNavTarget: (recipeId: string | null) => void;
  /** Set by the `wiki <query>` palette command when the user picks a
   * search hit; the Wiki panel pushes it onto its own back/forward stack. */
  wikiNavTarget: WikiNavTarget | null;
  setWikiNavTarget: (target: WikiNavTarget | null) => void;
  /** Set by an external-tool palette command (e.g. `mut`, `greenhouse`);
   * the matching ExternalToolPanel (by panelId) navigates its iframe. */
  externalToolNavTarget: ExternalToolNavTarget | null;
  setExternalToolNavTarget: (target: ExternalToolNavTarget | null) => void;
  /** Bumped by the `timers`/`events` palette commands, alongside
   * `setActiveSectionId("timers")` -- gives the Timers panel something to
   * flash-highlight so switching sections still reads as a deliberate jump,
   * not just a section change. */
  timersFocusTick: number;
  bumpTimersFocus: () => void;
  /** Set by the `value <item>` palette command; the Item Inspector panel
   * pre-fills a "clean" base-item lookup for it. */
  inspectorNavTarget: InspectorNavTarget | null;
  setInspectorNavTarget: (target: InspectorNavTarget | null) => void;
  /** Set by the `inv <ign>` palette command; the Inventory Value panel
   * pre-fills and resolves that IGN. */
  inventoryValueNavTarget: string | null;
  setInventoryValueNavTarget: (ign: string | null) => void;
  /** Set by the `ah <item>` palette command; the Auction House panel
   * selects it and shows its stats/sale-history detail pane. */
  selectedAuctionItemId: string | null;
  setSelectedAuctionItemId: (itemId: string | null) => void;
  /** The AI chat lives in a persistent docked drawer, not its own sidebar
   * section (docs/SPEC.md §8 M3.5 Stage 1 decision) -- this toggles it open
   * alongside whatever section is active. Not persisted; every launch
   * starts closed. */
  chatDrawerOpen: boolean;
  setChatDrawerOpen: (open: boolean) => void;
}

export interface RecipeNavTarget {
  itemId: string;
  tab: "recipe" | "uses";
}

export interface WikiNavTarget {
  source: string;
  title: string;
}

export interface ExternalToolNavTarget {
  panelId: string;
  url: string;
}

export interface InspectorNavTarget {
  itemId: string;
}

export const useUiStore = create<UiState>((set) => ({
  paletteOpen: false,
  setPaletteOpen: (open) => set({ paletteOpen: open }),
  settingsOpen: false,
  setSettingsOpen: (open) => set({ settingsOpen: open }),
  activeSectionId: "bazaar",
  setActiveSectionId: (sectionId) => set({ activeSectionId: sectionId }),
  selectedBazaarProductId: null,
  setSelectedBazaarProductId: (productId) => set({ selectedBazaarProductId: productId }),
  recipeNavTarget: null,
  setRecipeNavTarget: (target) => set({ recipeNavTarget: target }),
  forgeNavTarget: null,
  setForgeNavTarget: (recipeId) => set({ forgeNavTarget: recipeId }),
  wikiNavTarget: null,
  setWikiNavTarget: (target) => set({ wikiNavTarget: target }),
  externalToolNavTarget: null,
  setExternalToolNavTarget: (target) => set({ externalToolNavTarget: target }),
  timersFocusTick: 0,
  bumpTimersFocus: () => set((s) => ({ timersFocusTick: s.timersFocusTick + 1 })),
  inspectorNavTarget: null,
  setInspectorNavTarget: (target) => set({ inspectorNavTarget: target }),
  inventoryValueNavTarget: null,
  setInventoryValueNavTarget: (ign) => set({ inventoryValueNavTarget: ign }),
  selectedAuctionItemId: null,
  setSelectedAuctionItemId: (itemId) => set({ selectedAuctionItemId: itemId }),
  chatDrawerOpen: false,
  setChatDrawerOpen: (open) => set({ chatDrawerOpen: open }),
}));
