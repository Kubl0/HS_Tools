import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api, type BazaarInterval } from "@/services/api";
import { iconSrc } from "@/lib/iconSrc";
import { BazaarHistoryChart } from "./BazaarHistoryChart";
import { formatAge, formatPrice } from "./format";

interface BazaarDetailPaneProps {
  productId: string;
}

/** Live bazaar buy/sell + price history for one item -- shared by
 * BazaarPanel's own list/chart split and the Recipes/Forge split views
 * (docs/SPEC.md §8 M3.5 Stage 2). Resolves `productId` directly against the
 * bazaar; when it isn't a bazaar-tradeable id (pets, enchanted books, runes
 * -- see SPEC.md's "Item ID mismatches" gotcha) this renders an honest
 * empty state instead of guessing or going blank. */
export function BazaarDetailPane({ productId }: BazaarDetailPaneProps) {
  const [chartInterval, setChartInterval] = useState<BazaarInterval>("1h");

  const { data: quote, isLoading } = useQuery({
    queryKey: ["bazaar-product", productId],
    queryFn: () => api.getBazaarProduct(productId),
  });

  if (isLoading) {
    return (
      <div className="flex h-full items-center justify-center text-xs text-muted-foreground">
        Loading...
      </div>
    );
  }

  if (!quote) {
    return (
      <div className="flex h-full items-center justify-center px-4 text-center text-xs text-muted-foreground">
        No bazaar data for this item.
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
