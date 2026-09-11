import { create } from "zustand";

interface UiState {
  paletteOpen: boolean;
  setPaletteOpen: (open: boolean) => void;
  settingsOpen: boolean;
  setSettingsOpen: (open: boolean) => void;
  /** Set by the `bz <item>` palette command; the bazaar panel reflects it. */
  selectedBazaarProductId: string | null;
  setSelectedBazaarProductId: (productId: string | null) => void;
  /** Set by the `recipe <item>` / `uses <item>` palette commands. */
  recipeNavTarget: RecipeNavTarget | null;
  setRecipeNavTarget: (target: RecipeNavTarget | null) => void;
}

export interface RecipeNavTarget {
  itemId: string;
  tab: "recipe" | "uses";
}

export const useUiStore = create<UiState>((set) => ({
  paletteOpen: false,
  setPaletteOpen: (open) => set({ paletteOpen: open }),
  settingsOpen: false,
  setSettingsOpen: (open) => set({ settingsOpen: open }),
  selectedBazaarProductId: null,
  setSelectedBazaarProductId: (productId) => set({ selectedBazaarProductId: productId }),
  recipeNavTarget: null,
  setRecipeNavTarget: (target) => set({ recipeNavTarget: target }),
}));
