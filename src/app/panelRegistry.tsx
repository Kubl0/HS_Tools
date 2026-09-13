import { BazaarPanel } from "@/panels/bazaar/BazaarPanel";
import { ExternalToolPanel } from "@/panels/external/ExternalToolPanel";
import { EXTERNAL_TOOLS } from "@/panels/external/externalTools";
import { ForgePanel } from "@/panels/forge/ForgePanel";
import { LogViewerPanel } from "@/panels/logs/LogViewerPanel";
import { RecipePanel } from "@/panels/recipe/RecipePanel";
import { TimersPanel } from "@/panels/timers/TimersPanel";
import { WikiPanel } from "@/panels/wiki/WikiPanel";

export interface PanelDefinition {
  id: string;
  title: string;
  component: React.ComponentType;
}

// Every embedded external tool (docs/SPEC.md §3.5, §8 M3b) becomes a panel
// entry automatically -- adding a new tool means one entry in
// externalTools.ts, not a new component or a line here.
const externalToolPanels: PanelDefinition[] = EXTERNAL_TOOLS.map((tool) => ({
  id: tool.id,
  title: tool.title,
  component: () => <ExternalToolPanel tool={tool} />,
}));

// One entry per panel type. M4+ panels (auctions, profile, chat) register
// here as they're built.
export const PANEL_REGISTRY: PanelDefinition[] = [
  { id: "bazaar", title: "Bazaar", component: BazaarPanel },
  { id: "recipe", title: "Recipes", component: RecipePanel },
  { id: "forge", title: "Forge", component: ForgePanel },
  { id: "wiki", title: "Wiki", component: WikiPanel },
  { id: "timers", title: "Timers", component: TimersPanel },
  ...externalToolPanels,
  { id: "logs", title: "Logs", component: LogViewerPanel },
];
