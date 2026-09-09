import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Area,
  AreaChart,
  CartesianGrid,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import { cn } from "cn";
import { api, type BazaarInterval } from "@/services/api";
import { formatPrice } from "./format";

const INTERVALS: { value: BazaarInterval; label: string; lookbackSecs: number }[] = [
  { value: "5m", label: "5m", lookbackSecs: 24 * 3600 },
  { value: "1h", label: "1h", lookbackSecs: 7 * 24 * 3600 },
  { value: "1d", label: "1d", lookbackSecs: 90 * 24 * 3600 },
];

function formatTick(ts: number) {
  return new Date(ts * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

interface BazaarHistoryChartProps {
  productId: string;
  interval: BazaarInterval;
  onIntervalChange: (interval: BazaarInterval) => void;
}

export function BazaarHistoryChart({ productId, interval, onIntervalChange }: BazaarHistoryChartProps) {
  const lookbackSecs = INTERVALS.find((i) => i.value === interval)?.lookbackSecs ?? 86400;
  // Recomputed only when the query itself changes, so the range doesn't drift
  // (and refetch) on every render.
  const to = useMemo(() => Math.floor(Date.now() / 1000), [productId, interval]);
  const from = to - lookbackSecs;

  const { data, isLoading } = useQuery({
    queryKey: ["bazaar-history", productId, interval, from, to],
    queryFn: () => api.getBazaarHistory(productId, interval, from, to),
  });

  const points = (data ?? []).map((c) => ({
    time: c.bucket ?? 0,
    close: c.close ?? 0,
  }));

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center justify-end gap-1 border-b px-2 py-1">
        {INTERVALS.map((i) => (
          <button
            key={i.value}
            onClick={() => onIntervalChange(i.value)}
            className={cn(
              "rounded px-2 py-0.5 text-xs transition-colors",
              interval === i.value
                ? "bg-primary text-primary-foreground"
                : "text-muted-foreground hover:bg-muted"
            )}
          >
            {i.label}
          </button>
        ))}
      </div>
      <div className="min-h-0 flex-1 p-2">
        {isLoading ? (
          <div className="flex h-full items-center justify-center text-xs text-muted-foreground">Loading...</div>
        ) : points.length === 0 ? (
          <div className="flex h-full items-center justify-center text-xs text-muted-foreground">
            No history yet for this interval
          </div>
        ) : (
          <ResponsiveContainer width="100%" height="100%">
            <AreaChart data={points} margin={{ top: 4, right: 8, left: 0, bottom: 0 }}>
              <CartesianGrid strokeDasharray="3 3" className="stroke-border" vertical={false} />
              <XAxis
                dataKey="time"
                type="number"
                domain={["dataMin", "dataMax"]}
                tickFormatter={formatTick}
                tick={{ fontSize: 10 }}
                axisLine={false}
                tickLine={false}
              />
              <YAxis
                domain={["auto", "auto"]}
                tickFormatter={formatPrice}
                tick={{ fontSize: 10 }}
                width={48}
                axisLine={false}
                tickLine={false}
              />
              <Tooltip
                labelFormatter={(value) => new Date(Number(value) * 1000).toLocaleString()}
                formatter={(value) => [formatPrice(Number(value)), "price"]}
              />
              <Area
                type="monotone"
                dataKey="close"
                stroke="var(--chart-1)"
                fill="var(--chart-1)"
                fillOpacity={0.2}
                strokeWidth={1.5}
              />
            </AreaChart>
          </ResponsiveContainer>
        )}
      </div>
    </div>
  );
}
