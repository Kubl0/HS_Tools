import { Fragment, useRef } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { Layout, LayoutChangedMeta } from "react-resizable-panels";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { api } from "@/services/api";
import { PANEL_REGISTRY } from "./panelRegistry";

const PANEL_LAYOUT_KEY = ["panel-layout"];
const SAVE_DEBOUNCE_MS = 400;

export function PanelGrid() {
  const queryClient = useQueryClient();
  const saveTimeout = useRef<ReturnType<typeof setTimeout> | null>(null);

  const { data: savedLayout, isLoading } = useQuery({
    queryKey: PANEL_LAYOUT_KEY,
    queryFn: api.getPanelLayout,
  });

  function handleLayoutChanged(layout: Layout, meta: LayoutChangedMeta) {
    if (!meta.isUserInteraction) return;
    if (saveTimeout.current) clearTimeout(saveTimeout.current);
    saveTimeout.current = setTimeout(() => {
      api
        .setPanelLayout(layout)
        .then(() => queryClient.invalidateQueries({ queryKey: PANEL_LAYOUT_KEY }));
    }, SAVE_DEBOUNCE_MS);
  }

  if (isLoading) {
    return (
      <div className="flex h-full items-center justify-center text-sm text-muted-foreground">
        Loading layout...
      </div>
    );
  }

  return (
    <ResizablePanelGroup
      orientation="horizontal"
      defaultLayout={(savedLayout as Layout | null) ?? undefined}
      onLayoutChanged={handleLayoutChanged}
    >
      {PANEL_REGISTRY.map((panel, i) => (
        <Fragment key={panel.id}>
          {i > 0 && <ResizableHandle withHandle />}
          <ResizablePanel id={panel.id} minSize="15">
            <panel.component />
          </ResizablePanel>
        </Fragment>
      ))}
    </ResizablePanelGroup>
  );
}
