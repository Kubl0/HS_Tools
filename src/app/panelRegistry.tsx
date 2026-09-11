import { BazaarPanel } from "@/panels/bazaar/BazaarPanel";
import { LogViewerPanel } from "@/panels/logs/LogViewerPanel";
import { RecipePanel } from "@/panels/recipe/RecipePanel";

export interface PanelDefinition {
  id: string;
  title: string;
  component: React.ComponentType;
}

// One entry per panel type. M2+ panels (auctions, wiki, profile, chat)
// register here as they're built.
export const PANEL_REGISTRY: PanelDefinition[] = [
  { id: "bazaar", title: "Bazaar", component: BazaarPanel },
  { id: "recipe", title: "Recipes", component: RecipePanel },
  { id: "logs", title: "Logs", component: LogViewerPanel },
];
