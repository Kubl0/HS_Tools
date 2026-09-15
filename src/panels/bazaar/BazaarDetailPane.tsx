import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Gavel } from "lucide-react";
import { api, type BazaarInterval } from "@/services/api";
import type { AuctionStats } from "@/services/bindings";
import { iconSrc } from "@/lib/iconSrc";
import { BazaarHistoryChart } from "./BazaarHistoryChart";
import { formatAge, formatPrice } from "./format";

interface BazaarDetailPaneProps {
  productId: string;
}

/** Live bazaar buy/sell + price history for one item -- shared by
 * BazaarPanel's own list/chart split and the Recipes/Forge split views
 * (docs/SPEC.md §8 M3.5 Stage 2). Resolves `productId` directly against the
 * bazaar; `getBazaarProduct` returning `null` is itself the cheap "not
 * bazaar-tradeable" signal (no separate lookup needed) -- when that happens
 * this falls back to auction data (lowest BIN + median/p25/p75) instead of
 * presenting an auction-only item as if it just had no bazaar data
 * (docs/POST_M4_FIXES.md §5). Only when *both* sources come back empty does
 * it show the honest "nothing found" state. */
export function BazaarDetailPane({ productId }: BazaarDetailPaneProps) {
  const [chartInterval, setChartInterval] = useState<BazaarInterval>("1h");

  const { data: quote, isLoading } = useQuery({
    queryKey: ["bazaar-product", productId],
    queryFn: () => api.getBazaarProduct(productId),
  });

  const noBazaarData = !isLoading && !quote;

  const { data: lowestBin, isLoading: isLowestBinLoading } = useQuery({
    queryKey: ["lowest-bin", productId],
    queryFn: () => api.getLowestBin(productId),
    enabled: noBazaarData,
  });
  const { data: auctionStats, isLoading: isAuctionStatsLoading } = useQuery({
    queryKey: ["auction-stats", productId],
    queryFn: () => api.getAuctionStats(productId, 7),
    enabled: noBazaarData,
  });

  if (isLoading || (noBazaarData && (isLowestBinLoading || isAuctionStatsLoading))) {
    return (
      <div className="flex h-full items-center justify-center text-xs text-muted-foreground">
        Loading...
      </div>
    );
  }

  if (!quote) {
    const hasAuctionData = lowestBin != null || (auctionStats?.count ?? 0) > 0;
    if (hasAuctionData) {
      return (
        <AuctionDetailPane
          productId={productId}
          lowestBin={lowestBin ?? null}
          stats={auctionStats ?? null}
        />
      );
    }
    return (
      <div className="flex h-full items-center justify-center px-4 text-center text-xs text-muted-foreground">
        No bazaar or auction data for this item.
      </div>
    );
  }

  const icon = iconSrc(quote.icon_path);

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center justify-between gap-2 border-b px-2 py-1.5">
        <span className="flex min-w-0 items-center gap-1.5 truncate text-xs font-medium">
          {icon ? (
            <img src={icon} alt="" className="size-4 shrink-0 [image-rendering:pixelated]" />
          ) : null}
          <span className="truncate">{quote.name}</span>
        </span>
        <span className="shrink-0 text-[10px] text-muted-foreground">
          {formatAge(quote.data_age_seconds)}
        </span>
      </div>
      <div className="flex items-center gap-4 border-b px-2 py-1.5 text-xs">
        <span className="text-muted-foreground">
          Buy{" "}
          <span className="font-mono tabular-nums text-gold">
            {quote.buy_price !== null ? formatPrice(quote.buy_price) : "—"}
          </span>
        </span>
        <span className="text-muted-foreground">
          Sell{" "}
          <span className="font-mono tabular-nums">
            {quote.sell_price !== null ? formatPrice(quote.sell_price) : "—"}
          </span>
        </span>
      </div>
      <div className="min-h-0 flex-1">
        <BazaarHistoryChart
          productId={productId}
          interval={chartInterval}
          onIntervalChange={setChartInterval}
        />
      </div>
    </div>
  );
}

type LowestBin = Awaited<ReturnType<typeof api.getLowestBin>>;

interface AuctionDetailPaneProps {
  productId: string;
  lowestBin: LowestBin | null;
  stats: AuctionStats | null;
}

/** Auction-house fallback for `BazaarDetailPane` (docs/POST_M4_FIXES.md §5):
 * shown instead of the bazaar quote for an item that's never been
 * bazaar-tradeable at all (a BIN-only weapon, armor piece, etc.) rather than
 * presenting it as if the bazaar just had no data yet. Deliberately styled
 * differently from the bazaar view above -- a gavel icon and an "Auction
 * House" label instead of Buy/Sell -- so it reads as a different data
 * source, not a bazaar quote that happens to be missing fields. */
function AuctionDetailPane({ productId, lowestBin, stats }: AuctionDetailPaneProps) {
  const dataAgeSeconds = lowestBin?.data_age_seconds ?? stats?.data_age_seconds ?? 0;
  const name = lowestBin?.item_name ?? productId;

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center justify-between gap-2 border-b px-2 py-1.5">
        <span className="flex min-w-0 items-center gap-1.5 truncate text-xs font-medium">
          <Gavel className="size-3.5 shrink-0 text-cyan" />
          <span className="truncate">{name}</span>
        </span>
        <span className="shrink-0 text-[10px] text-muted-foreground">
          {formatAge(dataAgeSeconds)}
        </span>
      </div>
      <div className="border-b px-2 py-1 text-[10px] font-medium uppercase tracking-wide text-cyan">
        Auction house -- not bazaar-tradeable
      </div>
      <div className="flex items-center gap-4 border-b px-2 py-1.5 text-xs">
        <span className="text-muted-foreground">
          Lowest BIN{" "}
          <span className="font-mono tabular-nums text-gold">
            {lowestBin?.price != null ? formatPrice(lowestBin.price) : "—"}
          </span>
        </span>
      </div>
      {stats && stats.count > 0 ? (
        <div className="flex items-center gap-4 border-b px-2 py-1.5 text-xs">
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
            {stats.count} sale{stats.count === 1 ? "" : "s"} / 7d
          </span>
        </div>
      ) : (
        <div className="px-2 py-1.5 text-xs text-muted-foreground">
          No completed sales in the last 7 days.
        </div>
      )}
    </div>
  );
}
