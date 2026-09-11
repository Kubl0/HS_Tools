import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ArrowLeft, ArrowRight } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api } from "@/services/api";
import { useUiStore, type WikiNavTarget } from "@/store/uiStore";
import { WikiArticleView } from "./WikiArticleView";

const DEBOUNCE_MS = 250;
const SEARCH_LIMIT = 20;

interface NavState {
  stack: WikiNavTarget[];
  index: number; // -1 = nothing navigated to yet
}

export function WikiPanel() {
  const [query, setQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [nav, setNav] = useState<NavState>({ stack: [], index: -1 });

  const navTarget = useUiStore((s) => s.wikiNavTarget);
  const setNavTarget = useUiStore((s) => s.setWikiNavTarget);

  useEffect(() => {
    if (navTarget) {
      setNav((prev) => {
        const stack = [...prev.stack.slice(0, prev.index + 1), navTarget];
        return { stack, index: stack.length - 1 };
      });
      setNavTarget(null);
    }
  }, [navTarget, setNavTarget]);

  useEffect(() => {
    const timeout = setTimeout(() => setDebouncedQuery(query), DEBOUNCE_MS);
    return () => clearTimeout(timeout);
  }, [query]);

  const { data: searchResults } = useQuery({
    queryKey: ["wiki-search", debouncedQuery],
    queryFn: () => api.searchWiki(debouncedQuery, SEARCH_LIMIT),
    enabled: debouncedQuery.trim().length > 0,
  });

  function navigate(target: WikiNavTarget) {
    setNav((prev) => {
      const stack = [...prev.stack.slice(0, prev.index + 1), target];
      return { stack, index: stack.length - 1 };
    });
    setQuery("");
  }

  function goBack() {
    setNav((prev) => ({ ...prev, index: Math.max(0, prev.index - 1) }));
  }

  function goForward() {
    setNav((prev) => ({ ...prev, index: Math.min(prev.stack.length - 1, prev.index + 1) }));
  }

  const current = nav.index >= 0 ? nav.stack[nav.index] : null;
  const canGoBack = nav.index > 0;
  const canGoForward = nav.index < nav.stack.length - 1;

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-2 border-b px-3 py-2">
        <span className="text-sm font-medium text-muted-foreground">Wiki</span>
        <div className="ml-auto flex gap-1">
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
        </div>
      </div>

      <div className="border-b p-2">
        <Input
          placeholder="Search the wiki..."
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        {debouncedQuery.trim() && (
          <div className="mt-1 max-h-56 overflow-y-auto rounded border">
            {(searchResults ?? []).map((r) => (
              <button
                key={`${r.source}:${r.title}`}
                type="button"
                onClick={() => navigate({ source: r.source, title: r.title })}
                className="block w-full truncate px-2 py-1 text-left text-xs hover:bg-muted"
              >
                <span className="font-medium">{r.title}</span>
                <span className="ml-1.5 text-muted-foreground">{r.source_label}</span>
                {r.snippet && (
                  <span className="block truncate text-muted-foreground">{r.snippet}</span>
                )}
              </button>
            ))}
            {searchResults?.length === 0 && (
              <div className="px-2 py-1 text-xs text-muted-foreground">No matching pages</div>
            )}
          </div>
        )}
      </div>

      {!current && (
        <div className="flex flex-1 items-center justify-center px-4 text-center text-xs text-muted-foreground">
          Search the wiki, or use the &quot;wiki &lt;query&gt;&quot; palette command.
        </div>
      )}

      {current && (
        <div className="min-h-0 flex-1">
          <WikiArticleView
            source={current.source}
            title={current.title}
            onNavigate={(source, title) => navigate({ source, title })}
          />
        </div>
      )}
    </div>
  );
}
