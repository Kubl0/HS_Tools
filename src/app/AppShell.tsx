import { TooltipProvider } from "@/components/ui/tooltip";
import { Sidebar } from "./Sidebar";
import { SectionOutlet } from "./SectionOutlet";
import { SettingsDialog } from "./SettingsDialog";
import { CommandPalette } from "@/palette/CommandPalette";

export function AppShell() {
  return (
    <TooltipProvider>
      <div className="flex h-screen w-screen overflow-hidden bg-background text-foreground">
        <Sidebar />
        <SectionOutlet />
      </div>
      <CommandPalette />
      <SettingsDialog />
    </TooltipProvider>
  );
}
