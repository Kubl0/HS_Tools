import { TooltipProvider } from "@/components/ui/tooltip";
import { Toaster } from "@/components/ui/sonner";
import { Sidebar } from "./Sidebar";
import { SectionOutlet } from "./SectionOutlet";
import { SettingsDialog } from "./SettingsDialog";
import { CommandPalette } from "@/palette/CommandPalette";
import { ChatDrawer } from "@/panels/chat/ChatDrawer";
import { useTimerNotifications } from "./useTimerNotifications";

export function AppShell() {
  useTimerNotifications();

  return (
    <TooltipProvider>
      <div className="flex h-screen w-screen overflow-hidden bg-background text-foreground">
        <Sidebar />
        <SectionOutlet />
        <ChatDrawer />
      </div>
      <CommandPalette />
      <SettingsDialog />
      <Toaster />
    </TooltipProvider>
  );
}
