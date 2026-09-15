import {
  BookOpen,
  CalendarClock,
  Coins,
  Flame,
  Gavel,
  Grid2x2,
  Package2,
  ScrollText,
  Search,
  User,
  Wrench,
  type LucideIcon,
} from "lucide-react";
import { AuctionHousePanel } from "@/panels/auctionHouse/AuctionHousePanel";
import { BazaarPanel } from "@/panels/bazaar/BazaarPanel";
import { ExternalToolPanel } from "@/panels/external/ExternalToolPanel";
import { EXTERNAL_TOOLS } from "@/panels/external/externalTools";
import { ForgePanel } from "@/panels/forge/ForgePanel";
import { InspectorPanel } from "@/panels/inspector/InspectorPanel";
import { InventoryValuePanel } from "@/panels/inventoryValue/InventoryValuePanel";
import { LogViewerPanel } from "@/panels/logs/LogViewerPanel";
import { ProfilePanel } from "@/panels/profile/ProfilePanel";
import { RecipePanel } from "@/panels/recipe/RecipePanel";
import { TimersPanel } from "@/panels/timers/TimersPanel";
import { WikiPanel } from "@/panels/wiki/WikiPanel";

/** Sidebar section groups (docs/SPEC.md §8 M3.5 Stage 2), in display order.
 * "Player" added in M4a for the Profile panel -- distinct from "Crafting"
 * (item/recipe economy) since it's about a specific player's own progress,
 * not a shared market. */
export const SECTION_GROUPS = ["Market", "Crafting", "Player", "Reference", "System"] as const;
export type SectionGroup = (typeof SECTION_GROUPS)[number];

export interface PanelDefinition {
  id: string;
  title: string;
  group: SectionGroup;
  icon: LucideIcon;
  component: React.ComponentType;
}

// Every embedded external tool (docs/SPEC.md §3.5, §8 M3b) becomes a panel
// entry automatically -- adding a new tool means one entry in
// externalTools.ts, not a new component or a line here. `SectionOutlet`
// tells these apart from every other entry by checking EXTERNAL_TOOLS
// directly (see its own comment) rather than a field only it would read.
const externalToolPanels: PanelDefinition[] = EXTERNAL_TOOLS.map((tool) => ({
  id: tool.id,
  title: tool.title,
  group: "Reference",
  icon: Wrench,
  component: () => <ExternalToolPanel tool={tool} />,
}));

// One entry per panel type. M4+ panels (auctions, chat) register here as
// they're built.
export const PANEL_REGISTRY: PanelDefinition[] = [
  { id: "bazaar", title: "Bazaar", group: "Market", icon: Coins, component: BazaarPanel },
  {
    id: "auctionHouse",
    title: "Auction House",
    group: "Market",
    icon: Gavel,
    component: AuctionHousePanel,
  },
  { id: "forge", title: "Forge", group: "Market", icon: Flame, component: ForgePanel },
  { id: "recipe", title: "Recipes", group: "Crafting", icon: Grid2x2, component: RecipePanel },
  { id: "profile", title: "Profile", group: "Player", icon: User, component: ProfilePanel },
  {
    id: "inspector",
    title: "Item Inspector",
    group: "Player",
    icon: Search,
    component: InspectorPanel,
  },
  {
    id: "inventoryValue",
    title: "Inventory Value",
    group: "Player",
    icon: Package2,
    component: InventoryValuePanel,
  },
  { id: "wiki", title: "Wiki", group: "Reference", icon: BookOpen, component: WikiPanel },
  {
    id: "timers",
    title: "Timers",
    group: "Reference",
    icon: CalendarClock,
    component: TimersPanel,
  },
  ...externalToolPanels,
  { id: "logs", title: "Logs", group: "System", icon: ScrollText, component: LogViewerPanel },
];
