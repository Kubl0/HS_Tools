import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { api } from "@/services/api";
import { useUiStore } from "@/store/uiStore";
import { formatPrice } from "@/panels/bazaar/format";
import { ValuationBreakdown } from "./ValuationBreakdown";
import type { ActiveBinRef } from "@/services/bindings";

const SEARCH_DEBOUNCE_MS = 200;
const SEARCH_LIMIT = 20;

type InspectTarget =
  | { kind: "bytes"; value: string }
  | { kind: "bin"; listing: ActiveBinRef }
  | { kind: "id"; itemId: string };

/**
 * Item Inspector (docs/SPEC.md §8 M4d): paste a raw item, or select a real
 * currently-live auction listing, and see `value_item`'s full modifier
 * breakdown. Also the target of the `value <item>` palette command (a
 * "clean" base-item lookup via `inspectorNavTarget`).
 */
export function InspectorPanel() {
  const [target, setTarget] = useState<InspectTarget | null>(null);
  const [pasteInput, setPasteInput] = useState("");
  const [searchQuery, setSearchQuery] = useState("");
  const [debouncedSearchQuery, setDebouncedSearchQuery] = useState("");

  const navTarget = useUiStore((s) => s.inspectorNavTarget);
  const setNavTarget = useUiStore((s) => s.setInspectorNavTarget);

  useEffect(() => {
    if (navTarget) {
      setTarget({ kind: "id", itemId: navTarget.itemId });
      setNavTarget(null);
    }
  }, [navTarget, setNavTarget]);

  useEffect(() => {
    const timeout = setTimeout(() => setDebouncedSearchQuery(searchQuery), SEARCH_DEBOUNCE_MS);
    return () => clearTimeout(timeout);
  }, [searchQuery]);

  const { data: searchResults } = useQuery({
    queryKey: ["inspector-active-bins-search", debouncedSearchQuery],
    queryFn: () => api.searchActiveBins(debouncedSearchQuery, SEARCH_LIMIT),
    enabled: debouncedSearchQuery.trim().length > 0,
  });

  const valuation = useQuery({
    queryKey: ["inspector-valuation", target],
    queryFn: () => {
      if (target?.kind === "bytes") return api.valueItemBytes(target.value);
      if (target?.kind === "bin") return api.valueActiveBin(target.listing);
      if (target?.kind === "id") return api.valueItemById(target.itemId);
      throw new Error("no inspect target");
    },
    enabled: target !== null,
  });

  function handleInspectPaste() {
    const trimmed = pasteInput.trim();
    if (trimmed) setTarget({ kind: "bytes", value: trimmed });
  }

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-2 border-b px-3 py-2">
        <Search className="size-4 text-muted-foreground" />
        <span className="text-sm font-medium text-muted-foreground">Item Inspector</span>
      </div>

      <div className="flex flex-col gap-2 border-b px-3 py-2">
        <label className="text-xs text-muted-foreground" htmlFor="inspector-paste">
          Paste a raw item (base64 item_bytes)
        </label>
        <div className="flex items-start gap-2">
          <Textarea
            id="inspector-paste"
            placeholder="Paste item_bytes here..."
            value={pasteInput}
            onChange={(e) => setPasteInput(e.target.value)}
            className="h-16 resize-none font-mono text-xs"
          />
          <Button size="sm" disabled={!pasteInput.trim()} onClick={handleInspectPaste}>
            Inspect
          </Button>
        </div>
      </div>

      <div className="flex flex-col gap-2 border-b px-3 py-2">
        <label className="text-xs text-muted-foreground" htmlFor="inspector-search">
          Or select a real, currently-live auction listing
        </label>
        <Input
          id="inspector-search"
          placeholder="Search active BIN listings by item name..."
          value={searchQuery}
          onChange={(e) => setSearchQuery(e.target.value)}
          className="h-8"
        />
        {searchResults && searchResults.length > 0 && (
          <div className="flex max-h-40 flex-col gap-1 overflow-y-auto">
            {searchResults.map((r) => (
              <button
                key={r.uuid}
                type="button"
                onClick={() => setTarget({ kind: "bin", listing: r })}
                className="flex items-center justify-between gap-2 rounded-sm border border-border/60 px-2 py-1 text-left text-xs hover:border-primary"
              >
                <span className="truncate">{r.item_name}</span>
                <span className="shrink-0 tabular-nums text-muted-foreground">
                  {formatPrice(r.price ?? 0)}
                </span>
              </button>
            ))}
          </div>
        )}
        {debouncedSearchQuery.trim().length > 0 && searchResults?.length === 0 && (
          <p className="text-xs text-muted-foreground">No matching active listings.</p>
        )}
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto p-3">
        {target === null && (
          <p className="text-center text-xs text-muted-foreground">
            Paste an item or select a real listing above to see its sbc valuation.
          </p>
        )}
        {valuation.isLoading && (
          <p className="text-center text-xs text-muted-foreground">Valuing...</p>
        )}
        {valuation.isError && (
          <p className="text-center text-xs text-destructive">
            Couldn&apos;t value this item: {(valuation.error as Error).message}
          </p>
        )}
        {valuation.isSuccess && valuation.data === null && (
          <p className="text-center text-xs text-muted-foreground">
            That didn&apos;t decode to a real item -- check the pasted item_bytes.
          </p>
        )}
        {valuation.isSuccess && valuation.data && (
          <ValuationBreakdown valuation={valuation.data} />
        )}
      </div>
    </div>
  );
}
