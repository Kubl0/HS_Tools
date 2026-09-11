import { BazaarPanel } from "@/panels/bazaar/BazaarPanel";
import { ForgePanel } from "@/panels/forge/ForgePanel";
import { LogViewerPanel } from "@/panels/logs/LogViewerPanel";
import { RecipePanel } from "@/panels/recipe/RecipePanel";
import { WikiPanel } from "@/panels/wiki/WikiPanel";

export interface PanelDefinition {
  id: string;
  title: string;
  component: React.ComponentType;
}

// One entry per panel type. M4+ panels (auctions, profile, chat) register
// here as they're built.
export const PANEL_REGISTRY: PanelDefinition[] = [
  { id: "bazaar", title: "Bazaar", component: BazaarPanel },
  { id: "recipe", title: "Recipes", component: RecipePanel },
  { id: "forge", title: "Forge", component: ForgePanel },
  { id: "wiki", title: "Wiki", component: WikiPanel },
  { id: "logs", title: "Logs", component: LogViewerPanel },
];
