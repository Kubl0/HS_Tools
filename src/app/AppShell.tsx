import { TooltipProvider } from "@/components/ui/tooltip";
import { Toaster } from "@/components/ui/sonner";
import { Sidebar } from "./Sidebar";
import { SectionOutlet } from "./SectionOutlet";
import { SettingsDialog } from "./SettingsDialog";
import { CommandPalette } from "@/palette/CommandPalette";
import { useTimerNotifications } from "./useTimerNotifications";

export function AppShell() {
  useTimerNotifications();

  return (
    <TooltipProvider>
      <div className="flex h-screen w-screen overflow-hidden bg-background text-foreground">
        <Sidebar />
        <SectionOutlet />
      </div>
      <CommandPalette />
      <SettingsDialog />
      <Toaster />
    </TooltipProvider>
  );
}
