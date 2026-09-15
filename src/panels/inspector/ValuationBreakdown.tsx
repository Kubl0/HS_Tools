import { AlertTriangle } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { formatPrice } from "@/panels/bazaar/format";
import type { ItemValuation } from "@/services/bindings";

/**
 * The line-by-line modifier breakdown (docs/SPEC.md §8 M4d): base price,
 * then every priced `ValuationModifier` (name, unit price, credit %,
 * contribution), then every `UnpricedModifier` -- visually distinct, never
 * hidden or blended into the total (docs/SPEC.md §9's never-silently-zero
 * rule, made visible here rather than only true in the API response).
 * Shared by the Item Inspector and Inventory Value panels so there is one
 * definition of what a valuation breakdown looks like, not two.
 */
export function ValuationBreakdown({ valuation }: { valuation: ItemValuation }) {
  return (
    <div className="flex flex-col gap-2 text-xs">
      <div className="flex items-center justify-between rounded-sm border border-border/60 px-2 py-1.5">
        <span className="text-muted-foreground">Base price</span>
        <span className="tabular-nums">
          {valuation.base !== null ? formatPrice(valuation.base) : "—"}
        </span>
      </div>

      {valuation.modifiers.map((m) => (
        <div
          key={m.name}
          className="flex items-center justify-between gap-2 rounded-sm border border-border/60 px-2 py-1.5"
        >
          <span className="truncate">
            {m.name}
            {m.provisional && (
              <Badge
                variant="outline"
                className="ml-1.5 font-normal text-muted-foreground"
                title="Priced from a deliberately incomplete/unverified config table -- see docs/SPEC.md §8 M4c notes"
              >
                provisional
              </Badge>
            )}
          </span>
          <span className="shrink-0 tabular-nums text-muted-foreground">
            {/* unit_price/credit_pct/contribution are plain f64 in Rust (never
                actually null) -- TS sees `number | null` because specta widens
                every f64 field this way across this whole codebase (see e.g.
                BazaarQuote.buy_price); `?? 0` is a type-satisfying fallback
                that never actually triggers, not a real "absent" case like
                `valuation.base` below. */}
            {formatPrice(m.unit_price ?? 0)} × {m.quantity ?? 1} ×{" "}
            {((m.credit_pct ?? 0) * 100).toFixed(0)}%
          </span>
          <span className="shrink-0 tabular-nums">{formatPrice(m.contribution ?? 0)}</span>
        </div>
      ))}

      {valuation.unpriced.length > 0 && (
        <div className="mt-1 flex flex-col gap-1">
          <div className="flex items-center gap-1.5 text-muted-foreground">
            <AlertTriangle className="size-3.5" />
            Not priced ({valuation.unpriced.length}) -- excluded from the total above, not
            counted as zero
          </div>
          {valuation.unpriced.map((u) => (
            <div
              key={u.name}
              className="flex items-center justify-between gap-2 rounded-sm border border-dashed border-border/60 px-2 py-1.5 text-muted-foreground"
            >
              <span className="truncate">{u.name}</span>
              <span className="truncate text-[11px]">{u.raw}</span>
            </div>
          ))}
        </div>
      )}

      <div className="mt-1 flex items-center justify-between border-t px-2 pt-2 font-medium">
        <span>sbc valuation</span>
        <span className="tabular-nums">{formatPrice(valuation.total ?? 0)}</span>
      </div>
      <p className="text-[11px] text-muted-foreground/70">
        This is an sbc valuation, not a networth figure -- numbers will differ from SkyCrypt by
        design. The breakdown above is what makes a discrepancy inspectable instead of
        mysterious.
      </p>
    </div>
  );
}
