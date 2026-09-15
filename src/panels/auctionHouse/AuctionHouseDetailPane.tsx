import { useQuery } from "@tanstack/react-query";
import { Gavel } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { ScrollArea } from "@/components/ui/scroll-area";
import { api } from "@/services/api";
import { formatAge, formatPrice } from "@/panels/bazaar/format";

const STATS_WINDOW_DAYS = 7;

interface AuctionHouseDetailPaneProps {
  itemId: string;
}

/** Lowest BIN + p25/median/p75 + a raw sale-history list for one item,
 * selected from the AH panel's own browse/search list (docs/POST_M4_FIXES.md
 * §6). All three come from `get_lowest_bin`/`get_auction_stats`/
 * `get_sale_history` -- existed since M2a, never had a UI surface before
 * this panel. Unlike `BazaarDetailPane`'s `AuctionDetailPane` fallback (which
 * frames this same data as "not bazaar-tradeable"), this is the panel's own
 * primary view, so it doesn't carry that framing -- an item can be looked up
 * here regardless of whether it's also bazaar-tradeable. */
export function AuctionHouseDetailPane({ itemId }: AuctionHouseDetailPaneProps) {
  const { data: lowestBin, isLoading: isLowestBinLoading } = useQuery({
    queryKey: ["lowest-bin", itemId],
    queryFn: () => api.getLowestBin(itemId),
  });
  const { data: stats, isLoading: isStatsLoading } = useQuery({
    queryKey: ["auction-stats", itemId],
    queryFn: () => api.getAuctionStats(itemId, STATS_WINDOW_DAYS),
  });
  const { data: sales, isLoading: isSalesLoading } = useQuery({
    queryKey: ["sale-history", itemId],
    queryFn: () => api.getSaleHistory(itemId, STATS_WINDOW_DAYS),
  });

  const isLoading = isLowestBinLoading || isStatsLoading || isSalesLoading;
  const name = lowestBin?.item_name ?? sales?.[0]?.item_name ?? itemId;

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center justify-between gap-2 border-b px-2 py-1.5">
        <span className="flex min-w-0 items-center gap-1.5 truncate text-xs font-medium">
          <Gavel className="size-3.5 shrink-0 text-cyan" />
          <span className="truncate">{name}</span>
        </span>
        {lowestBin && (
          <span className="shrink-0 text-[10px] text-muted-foreground">
            {formatAge(lowestBin.data_age_seconds)}
          </span>
        )}
      </div>

      {isLoading ? (
        <div className="flex flex-1 items-center justify-center text-xs text-muted-foreground">
          Loading...
        </div>
      ) : (
        <>
          <div className="flex items-center gap-4 border-b px-2 py-1.5 text-xs">
            <span className="text-muted-foreground">
              Lowest BIN{" "}
              <span className="font-mono tabular-nums text-gold">
                {lowestBin?.price != null ? formatPrice(lowestBin.price) : "—"}
              </span>
            </span>
          </div>
          <div className="flex items-center gap-4 border-b px-2 py-1.5 text-xs">
            {stats && stats.count > 0 ? (
              <>
                <span className="text-muted-foreground">
                  P25{" "}
                  <span className="font-mono tabular-nums">
                    {stats.p25 != null ? formatPrice(stats.p25) : "—"}
                  </span>
                </span>
                <span className="text-muted-foreground">
                  Median{" "}
                  <span className="font-mono tabular-nums">
                    {stats.median != null ? formatPrice(stats.median) : "—"}
                  </span>
                </span>
                <span className="text-muted-foreground">
                  P75{" "}
                  <span className="font-mono tabular-nums">
                    {stats.p75 != null ? formatPrice(stats.p75) : "—"}
                  </span>
                </span>
                <span className="ml-auto text-muted-foreground">
                  {stats.count} sale{stats.count === 1 ? "" : "s"} / {STATS_WINDOW_DAYS}d
                </span>
              </>
            ) : (
              <span className="text-muted-foreground">
                No completed sales in the last {STATS_WINDOW_DAYS} days.
              </span>
            )}
          </div>

          <div className="border-b px-2 py-1 text-[10px] font-medium text-muted-foreground">
            Sale history
          </div>
          <ScrollArea className="min-h-0 flex-1">
            {sales && sales.length > 0 ? (
              <table className="w-full text-xs">
                <tbody>
                  {sales.map((sale) => (
                    <tr key={sale.uuid} className="border-b border-border/50">
                      <td className="px-2 py-1 text-muted-foreground">
                        {sale.ts != null ? formatAge(Date.now() / 1000 - sale.ts) : "—"}
                      </td>
                      <td className="px-2 py-1">
                        <Badge
                          variant="outline"
                          className="font-normal text-muted-foreground"
                        >
                          {sale.bin ? "BIN" : "Auction"}
                        </Badge>
                      </td>
                      <td className="px-2 py-1 text-right tabular-nums text-gold">
                        {sale.price != null ? formatPrice(sale.price) : "—"}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            ) : (
              <div className="px-2 py-4 text-center text-xs text-muted-foreground">
                No completed sales in the last {STATS_WINDOW_DAYS} days.
              </div>
            )}
          </ScrollArea>
        </>
      )}
    </div>
  );
}
