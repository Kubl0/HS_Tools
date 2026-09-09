import { TooltipProvider } from "@/components/ui/tooltip";
import { PanelGrid } from "./PanelGrid";
import { SettingsDialog } from "./SettingsDialog";
import { CommandPalette } from "@/palette/CommandPalette";

export function AppShell() {
  return (
    <TooltipProvider>
      <div className="flex h-screen w-screen flex-col overflow-hidden bg-background text-foreground">
        <div className="min-h-0 flex-1">
          <PanelGrid />
        </div>
      </div>
      <CommandPalette />
      <SettingsDialog />
    </TooltipProvider>
  );
}
