import { useEffect, useState } from "react";
import { useUiStore } from "@/store/uiStore";
import type { ExternalTool } from "./externalTools";
import { WebviewPanel } from "./WebviewPanel";

/** Wires one `ExternalTool` config entry up to the palette's nav-target
 * hook, following the same external-nav-target pattern as the recipe/forge/
 * wiki panels: the palette sets it, this effect consumes it and resets it
 * to null. */
export function ExternalToolPanel({ tool }: { tool: ExternalTool }) {
  const [url, setUrl] = useState(tool.routes[0].url);
  const navTarget = useUiStore((s) => s.externalToolNavTarget);
  const setNavTarget = useUiStore((s) => s.setExternalToolNavTarget);

  useEffect(() => {
    if (navTarget && navTarget.panelId === tool.id) {
      setUrl(navTarget.url);
      setNavTarget(null);
    }
  }, [navTarget, setNavTarget, tool.id]);

  return <WebviewPanel title={tool.title} url={url} />;
}
