import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { cn } from "cn";
import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { api } from "@/services/api";
import { useUiStore } from "@/store/uiStore";
import { formatCount, formatPrice } from "@/panels/bazaar/format";
import { formatDuration } from "@/panels/forge/format";
import { AuctionHouseDetailPane } from "./AuctionHouseDetailPane";

const DEBOUNCE_MS = 200;
const SEARCH_LIMIT = 50;
const BROWSE_LIMIT = 300;
const TICK_MS = 30_000;

/** Search/browse the live `active_bins` snapshot, with a stats + sale-history
 * detail pane for whichever item is selected (docs/POST_M4_FIXES.md §6) --
 * `get_lowest_bin`/`get_sale_history`/`get_auction_stats` existed since M2a
 * but never had a panel of their own, only indirect use via
 * Recipes/Forge's `BazaarDetailPane` fallback (§5). Mirrors `BazaarPanel`'s
 * own search-list + resizable-detail layout for consistency with the rest
 * of the Market group. */
export function AuctionHousePanel() {
  const [query, setQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [selectedItemId, setSelectedItemId] = useState<string | null>(null);
  const [now, setNow] = useState(() => Date.now() / 1000);

  const selectedFromPalette = useUiStore((s) => s.selectedAuctionItemId);
  const setSelectedFromPalette = useUiStore((s) => s.setSelectedAuctionItemId);

  useEffect(() => {
    const timeout = setTimeout(() => setDebouncedQuery(query), DEBOUNCE_MS);
    return () => clearTimeout(timeout);
  }, [query]);

  useEffect(() => {
    if (selectedFromPalette) {
      setSelectedItemId(selectedFromPalette);
      setSelectedFromPalette(null);
    }
  }, [selectedFromPalette, setSelectedFromPalette]);

  useEffect(() => {
    const interval = setInterval(() => setNow(Date.now() / 1000), TICK_MS);
    return () => clearInterval(interval);
  }, []);

  const { data, isLoading } = useQuery({
    queryKey: ["active-bins-search", debouncedQuery],
    queryFn: () =>
      api.searchActiveBins(debouncedQuery, debouncedQuery.trim() ? SEARCH_LIMIT : BROWSE_LIMIT),
    refetchInterval: 60_000,
  });

  const rows = data ?? [];

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center justify-between gap-2 border-b px-3 py-2">
        <span className="text-sm font-medium text-muted-foreground">Auction House</span>
        {rows.length > 0 && (
          <Badge variant="outline" className="font-normal text-muted-foreground">
            {rows.length} listing{rows.length === 1 ? "" : "s"}
          </Badge>
        )}
      </div>
      <ResizablePanelGroup orientation="vertical" className="min-h-0 flex-1">
        <ResizablePanel id="ah-list" minSize="30">
          <div className="flex h-full flex-col">
            <div className="p-2">
              <Input
                placeholder="Search active auctions..."
                value={query}
                onChange={(e) => setQuery(e.target.value)}
              />
            </div>
            <ScrollArea className="min-h-0 flex-1">
              <table className="w-full text-xs">
                <thead className="sticky top-0 bg-background">
                  <tr className="border-b text-muted-foreground">
                    <th className="px-2 py-1.5 text-left font-medium">Name</th>
                    <th className="px-2 py-1.5 text-right font-medium">Price</th>
                    <th className="px-2 py-1.5 text-right font-medium">Count</th>
                    <th className="px-2 py-1.5 text-right font-medium">Ends in</th>
                  </tr>
                </thead>
                <tbody>
                  {isLoading && (
                    <tr>
                      <td colSpan={4} className="px-2 py-4 text-center text-muted-foreground">
                        Loading...
                      </td>
                    </tr>
                  )}
                  {!isLoading && rows.length === 0 && (
                    <tr>
                      <td colSpan={4} className="px-2 py-4 text-center text-muted-foreground">
                        No matching auctions
                      </td>
                    </tr>
                  )}
                  {rows.map((row) => {
                    const endsInSecs = row.ends_at != null ? row.ends_at - now : null;
                    return (
                      <tr
                        key={row.uuid}
                        onClick={() => setSelectedItemId(row.item_id)}
                        className={cn(
                          "cursor-pointer border-b border-border/50 hover:bg-muted",
                          selectedItemId === row.item_id && "bg-muted",
                        )}
                      >
                        <td className="max-w-0 px-2 py-1 font-medium">
                          <span className="block truncate">{row.item_name}</span>
                        </td>
                        <td className="px-2 py-1 text-right tabular-nums">
                          {row.price !== null ? (
                            formatPrice(row.price)
                          ) : (
                            <span className="text-muted-foreground">—</span>
                          )}
                        </td>
                        <td className="px-2 py-1 text-right tabular-nums">
                          {formatCount(row.count)}
                        </td>
                        <td className="px-2 py-1 text-right tabular-nums text-muted-foreground">
                          {endsInSecs !== null
                            ? endsInSecs > 0
                              ? formatDuration(endsInSecs)
                              : "ended"
                            : "—"}
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </ScrollArea>
          </div>
        </ResizablePanel>
        {selectedItemId && (
          <>
            <ResizableHandle withHandle />
            <ResizablePanel id="ah-detail" minSize="25">
              <AuctionHouseDetailPane itemId={selectedItemId} />
            </ResizablePanel>
          </>
        )}
      </ResizablePanelGroup>
    </div>
  );
}
