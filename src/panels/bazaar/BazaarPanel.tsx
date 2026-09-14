import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ArrowDown, ArrowUp } from "lucide-react";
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
import { iconSrc } from "@/lib/iconSrc";
import { BazaarDetailPane } from "./BazaarDetailPane";
import { formatAge, formatCount, formatPrice } from "./format";

const DEBOUNCE_MS = 200;
const SEARCH_LIMIT = 50;
const BROWSE_LIMIT = 500;

type SortKey = "name" | "buyPrice" | "sellPrice" | "spread" | "buyOrders" | "sellOrders";
type SortDir = "asc" | "desc";

interface Row {
  productId: string;
  name: string;
  iconPath: string | null;
  /** null when Hypixel's price is missing/non-finite — render as unavailable, never as 0. */
  buyPrice: number | null;
  sellPrice: number | null;
  spread: number | null;
  buyOrders: number;
  sellOrders: number;
  dataAgeSeconds: number;
}

/** Nulls (no data) always sort last, regardless of direction. */
function compareNullableNumber(a: number | null, b: number | null, dir: 1 | -1): number {
  if (a === null) return b === null ? 0 : 1;
  if (b === null) return -1;
  return (a - b) * dir;
}

function priceCell(value: number | null) {
  return value === null ? <span className="text-muted-foreground">—</span> : formatPrice(value);
}

const COLUMNS: { key: SortKey; label: string; defaultDir: SortDir }[] = [
  { key: "name", label: "Name", defaultDir: "asc" },
  { key: "buyPrice", label: "Buy", defaultDir: "desc" },
  { key: "sellPrice", label: "Sell", defaultDir: "desc" },
  { key: "spread", label: "Spread", defaultDir: "desc" },
  { key: "buyOrders", label: "Buy Ord", defaultDir: "desc" },
  { key: "sellOrders", label: "Sell Ord", defaultDir: "desc" },
];

export function BazaarPanel() {
  const [query, setQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [sortKey, setSortKey] = useState<SortKey>("name");
  const [sortDir, setSortDir] = useState<SortDir>("asc");
  const [selectedProductId, setSelectedProductId] = useState<string | null>(null);

  const selectedFromPalette = useUiStore((s) => s.selectedBazaarProductId);
  const setSelectedFromPalette = useUiStore((s) => s.setSelectedBazaarProductId);

  useEffect(() => {
    const timeout = setTimeout(() => setDebouncedQuery(query), DEBOUNCE_MS);
    return () => clearTimeout(timeout);
  }, [query]);

  useEffect(() => {
    if (selectedFromPalette) {
      setSelectedProductId(selectedFromPalette);
      setSelectedFromPalette(null);
    }
  }, [selectedFromPalette, setSelectedFromPalette]);

  const { data, isLoading } = useQuery({
    queryKey: ["bazaar-search", debouncedQuery],
    queryFn: () =>
      api.searchBazaar(debouncedQuery, debouncedQuery.trim() ? SEARCH_LIMIT : BROWSE_LIMIT),
    refetchInterval: 60_000,
  });

  const rows: Row[] = (data ?? []).map((q) => ({
    productId: q.product_id,
    name: q.name,
    iconPath: q.icon_path,
    buyPrice: q.buy_price,
    sellPrice: q.sell_price,
    spread: q.buy_price !== null && q.sell_price !== null ? q.buy_price - q.sell_price : null,
    buyOrders: q.buy_orders,
    sellOrders: q.sell_orders,
    dataAgeSeconds: q.data_age_seconds,
  }));

  const sorted = [...rows].sort((a, b) => {
    const dir = sortDir === "asc" ? 1 : -1;
    if (sortKey === "name") return a.name.localeCompare(b.name) * dir;
    return compareNullableNumber(a[sortKey], b[sortKey], dir);
  });

  function handleSort(key: SortKey) {
    if (key === sortKey) {
      setSortDir((d) => (d === "asc" ? "desc" : "asc"));
    } else {
      setSortKey(key);
      setSortDir(COLUMNS.find((c) => c.key === key)?.defaultDir ?? "asc");
    }
  }

  const freshestAge = rows.length > 0 ? Math.min(...rows.map((r) => r.dataAgeSeconds)) : null;

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center justify-between gap-2 border-b px-3 py-2">
        <span className="text-sm font-medium text-muted-foreground">Bazaar</span>
        {freshestAge !== null && (
          <Badge variant="outline" className="font-normal text-muted-foreground">
            {formatAge(freshestAge)}
          </Badge>
        )}
      </div>
      <ResizablePanelGroup orientation="vertical" className="min-h-0 flex-1">
        <ResizablePanel id="bazaar-list" minSize="30">
          <div className="flex h-full flex-col">
            <div className="p-2">
              <Input
                placeholder="Search bazaar items..."
                value={query}
                onChange={(e) => setQuery(e.target.value)}
              />
            </div>
            <ScrollArea className="min-h-0 flex-1">
              <table className="w-full text-xs">
                <thead className="sticky top-0 bg-background">
                  <tr className="border-b text-muted-foreground">
                    {COLUMNS.map((col) => (
                      <th
                        key={col.key}
                        onClick={() => handleSort(col.key)}
                        className={cn(
                          "cursor-pointer px-2 py-1.5 text-left font-medium select-none hover:text-foreground",
                          col.key !== "name" && "text-right"
                        )}
                      >
                        <span className="inline-flex items-center gap-0.5">
                          {col.label}
                          {sortKey === col.key &&
                            (sortDir === "asc" ? (
                              <ArrowUp className="size-3" />
                            ) : (
                              <ArrowDown className="size-3" />
                            ))}
                        </span>
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {isLoading && (
                    <tr>
                      <td colSpan={COLUMNS.length} className="px-2 py-4 text-center text-muted-foreground">
                        Loading...
                      </td>
                    </tr>
                  )}
                  {!isLoading && sorted.length === 0 && (
                    <tr>
                      <td colSpan={COLUMNS.length} className="px-2 py-4 text-center text-muted-foreground">
                        No matching products
                      </td>
                    </tr>
                  )}
                  {sorted.map((row) => {
                    const icon = iconSrc(row.iconPath);
                    return (
                    <tr
                      key={row.productId}
                      onClick={() => setSelectedProductId(row.productId)}
                      className={cn(
                        "cursor-pointer border-b border-border/50 hover:bg-muted",
                        selectedProductId === row.productId && "bg-muted"
                      )}
                    >
                      <td className="px-2 py-1 font-medium">
                        <div className="flex items-center gap-1.5">
                          {icon ? (
                            <img
                              src={icon}
                              alt=""
                              className="size-4 shrink-0 [image-rendering:pixelated]"
                            />
                          ) : null}
                          <span className="truncate">{row.name}</span>
                        </div>
                      </td>
                      <td className="px-2 py-1 text-right tabular-nums">{priceCell(row.buyPrice)}</td>
                      <td className="px-2 py-1 text-right tabular-nums">{priceCell(row.sellPrice)}</td>
                      <td className="px-2 py-1 text-right tabular-nums">{priceCell(row.spread)}</td>
                      <td className="px-2 py-1 text-right tabular-nums">{formatCount(row.buyOrders)}</td>
                      <td className="px-2 py-1 text-right tabular-nums">{formatCount(row.sellOrders)}</td>
                    </tr>
                    );
                  })}
                </tbody>
              </table>
            </ScrollArea>
          </div>
        </ResizablePanel>
        {selectedProductId && (
          <>
            <ResizableHandle withHandle />
            <ResizablePanel id="bazaar-chart" minSize="25">
              <BazaarDetailPane productId={selectedProductId} />
            </ResizablePanel>
          </>
        )}
      </ResizablePanelGroup>
    </div>
  );
}
