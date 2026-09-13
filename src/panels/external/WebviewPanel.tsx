import { useEffect, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ArrowLeft, ArrowRight, ExternalLink, RotateCw } from "lucide-react";
import { Button } from "@/components/ui/button";

interface WebviewPanelProps {
  title: string;
  /** The URL the caller wants shown right now (e.g. a palette nav target).
   * Pushed onto this component's own history stack when it changes --
   * back/forward move within that stack, not the iframe's own session
   * history (see the note below on why). */
  url: string;
}

interface NavState {
  stack: string[];
  index: number;
}

/**
 * Hosts an external site in a panel exactly as the site itself renders it
 * (docs/SPEC.md §3.5) -- no scraping, no reimplementation. Generic: takes
 * whatever `url` it's given, reusable for any community tool via
 * `externalTools.ts`.
 *
 * The embedded content is cross-origin and therefore opaque to us by design
 * (CLAUDE.md rule 5: embedded panels are invisible to the AI) -- confirmed
 * the hard way: `iframe.contentWindow.history` throws
 * ("Blocked a frame with origin ... from accessing a cross-origin frame")
 * just reading the property, contrary to what the HTML spec's own
 * cross-origin-accessible-members list would suggest. So back/forward here
 * are **our own** stack of URLs this panel has been asked to show (palette
 * jumps, mainly), not the embedded site's session history -- clicking
 * links *inside* the embedded site is invisible to us and isn't covered by
 * these buttons, same opacity as everything else about it.
 */
export function WebviewPanel({ title, url }: WebviewPanelProps) {
  const [nav, setNav] = useState<NavState>({ stack: [url], index: 0 });
  const [reloadNonce, setReloadNonce] = useState(0);

  useEffect(() => {
    setNav((prev) => {
      if (prev.stack[prev.index] === url) return prev;
      const stack = [...prev.stack.slice(0, prev.index + 1), url];
      return { stack, index: stack.length - 1 };
    });
  }, [url]);

  const currentUrl = nav.stack[nav.index];
  const canGoBack = nav.index > 0;
  const canGoForward = nav.index < nav.stack.length - 1;

  function goBack() {
    setNav((prev) => ({ ...prev, index: Math.max(0, prev.index - 1) }));
  }

  function goForward() {
    setNav((prev) => ({ ...prev, index: Math.min(prev.stack.length - 1, prev.index + 1) }));
  }

  function reload() {
    // Forces a full iframe remount (via the `key` below) rather than
    // relying on same-value `src` reassignment actually re-navigating,
    // which isn't reliably specified browser-to-browser.
    setReloadNonce((n) => n + 1);
  }

  function openInBrowser() {
    void openUrl(currentUrl);
  }

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-1 border-b px-2 py-1.5">
        <Button
          variant="ghost"
          size="icon-sm"
          disabled={!canGoBack}
          onClick={goBack}
          aria-label="Back"
        >
          <ArrowLeft className="size-3.5" />
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          disabled={!canGoForward}
          onClick={goForward}
          aria-label="Forward"
        >
          <ArrowRight className="size-3.5" />
        </Button>
        <Button variant="ghost" size="icon-sm" onClick={reload} aria-label="Reload">
          <RotateCw className="size-3.5" />
        </Button>
        <span className="truncate text-sm font-medium">{title}</span>
        <Button
          variant="ghost"
          size="icon-sm"
          className="ml-auto"
          onClick={openInBrowser}
          aria-label="Open in browser"
        >
          <ExternalLink className="size-3.5" />
        </Button>
      </div>
      <iframe
        key={`${currentUrl}:${reloadNonce}`}
        src={currentUrl}
        title={title}
        className="block h-full min-h-0 w-full flex-1 border-0"
      />
    </div>
  );
}
