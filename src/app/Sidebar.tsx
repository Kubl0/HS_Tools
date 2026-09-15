import { MessageSquare } from "lucide-react";
import { cn } from "cn";
import { useUiStore } from "@/store/uiStore";
import { PANEL_REGISTRY, SECTION_GROUPS } from "./panelRegistry";

/** VS Code/Discord-style section list (docs/SPEC.md §8 M3.5 Stage 2): one
 * section fills the window at a time, grouped by workflow rather than by
 * build order so later panels (M4 Character, M6 Guides) have an obvious
 * home without restructuring. The AI chat is a persistent docked drawer
 * instead of a section of its own (§8 M3.5 Stage 1's explicit decision) --
 * this toggle button is its only entry point besides the drawer's own close
 * button. */
export function Sidebar() {
  const activeSectionId = useUiStore((s) => s.activeSectionId);
  const setActiveSectionId = useUiStore((s) => s.setActiveSectionId);
  const chatDrawerOpen = useUiStore((s) => s.chatDrawerOpen);
  const setChatDrawerOpen = useUiStore((s) => s.setChatDrawerOpen);

  return (
    <nav className="flex h-full w-56 shrink-0 flex-col overflow-y-auto border-r bg-sidebar px-2.5 py-3">
      <div className="px-1.5 pb-3 font-mono text-sm font-semibold text-sidebar-foreground">
        sbc
      </div>
      {SECTION_GROUPS.map((group) => {
        const panels = PANEL_REGISTRY.filter((p) => p.group === group);
        if (panels.length === 0) return null;
        return (
          <div key={group} className="mb-1">
            <div className="px-1.5 pb-1 pt-2 text-[11px] text-muted-foreground">{group}</div>
            {panels.map((panel) => {
              const Icon = panel.icon;
              const active = activeSectionId === panel.id;
              return (
                <button
                  key={panel.id}
                  type="button"
                  onClick={() => setActiveSectionId(panel.id)}
                  className={cn(
                    "flex w-full items-center gap-2.5 rounded-sm border-l-2 border-transparent px-2 py-1.5 text-left text-sm text-muted-foreground hover:bg-sidebar-accent",
                    active &&
                      "border-l-primary bg-sidebar-accent font-medium text-sidebar-accent-foreground",
                  )}
                >
                  <Icon className={cn("size-4 shrink-0", active && "text-primary")} />
                  <span className="truncate">{panel.title}</span>
                </button>
              );
            })}
          </div>
        );
      })}
      <button
        type="button"
        onClick={() => setChatDrawerOpen(!chatDrawerOpen)}
        className={cn(
          "mt-auto flex w-full items-center gap-2.5 rounded-sm border-l-2 border-transparent px-2 py-1.5 text-left text-sm text-muted-foreground hover:bg-sidebar-accent",
          chatDrawerOpen && "border-l-primary bg-sidebar-accent font-medium text-sidebar-accent-foreground",
        )}
      >
        <MessageSquare className={cn("size-4 shrink-0", chatDrawerOpen && "text-primary")} />
        <span className="truncate">AI Chat</span>
      </button>
    </nav>
  );
}
