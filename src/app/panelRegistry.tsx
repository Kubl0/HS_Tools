import { LogViewerPanel } from "@/panels/logs/LogViewerPanel";

export interface PanelDefinition {
  id: string;
  title: string;
  component: React.ComponentType;
}

// One entry per panel type. M1+ panels (bazaar, auctions, craft, wiki,
// profile, chat) register here as they're built.
export const PANEL_REGISTRY: PanelDefinition[] = [
  { id: "logs", title: "Logs", component: LogViewerPanel },
];
