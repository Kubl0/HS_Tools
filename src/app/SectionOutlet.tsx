import { cn } from "cn";
import { EXTERNAL_TOOLS } from "@/panels/external/externalTools";
import { useUiStore } from "@/store/uiStore";
import { PANEL_REGISTRY } from "./panelRegistry";

const KEEP_MOUNTED_IDS = new Set(EXTERNAL_TOOLS.map((t) => t.id));

/**
 * Mounts the active sidebar section full-window (docs/SPEC.md §8 M3.5
 * Stage 2) -- replaces the old always-visible `react-resizable-panels` grid
 * (formerly `PanelGrid.tsx`). Every section unmounts on switch-away and
 * re-fetches from the already-warm TanStack Query cache on return, *except*
 * webview-backed sections (Sky Mutations et al.): their `<iframe>` and its
 * own back/forward stack (`WebviewPanel.tsx`) would otherwise reload from
 * scratch, losing e.g. a half-built greenhouse layout -- those stay mounted
 * and are only hidden via CSS.
 */
export function SectionOutlet() {
  const activeSectionId = useUiStore((s) => s.activeSectionId);

  return (
    <div className="h-full min-w-0 flex-1">
      {PANEL_REGISTRY.map((panel) => {
        const active = activeSectionId === panel.id;
        if (KEEP_MOUNTED_IDS.has(panel.id)) {
          return (
            <div key={panel.id} className={cn("h-full", !active && "hidden")}>
              <panel.component />
            </div>
          );
        }
        return active ? (
          <div key={panel.id} className="h-full">
            <panel.component />
          </div>
        ) : null;
      })}
    </div>
  );
}
