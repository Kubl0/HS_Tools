import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ChevronDown, ChevronRight, Package2, X } from "lucide-react";
import { cn } from "cn";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api } from "@/services/api";
import { useUiStore } from "@/store/uiStore";
import { formatAge, formatPrice } from "@/panels/bazaar/format";
import { ValuationBreakdown } from "@/panels/inspector/ValuationBreakdown";
import { useIgnResolve } from "./useIgnResolve";
import type { ItemValuation } from "@/services/bindings";

function ValuationRow({ valuation }: { valuation: ItemValuation }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="rounded-sm border border-border/60">
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        className="flex w-full items-center justify-between gap-2 px-2 py-1.5 text-left text-xs"
      >
        <span className="flex min-w-0 items-center gap-1.5">
          {open ? (
            <ChevronDown className="size-3.5 shrink-0 text-muted-foreground" />
          ) : (
            <ChevronRight className="size-3.5 shrink-0 text-muted-foreground" />
          )}
          <span className="truncate">{valuation.item_label ?? "Unknown item"}</span>
        </span>
        <span className="flex shrink-0 items-center gap-2">
          {valuation.unpriced.length > 0 && (
            <Badge variant="outline" className="font-normal text-muted-foreground">
              {valuation.unpriced.length} not priced
            </Badge>
          )}
          <span className="tabular-nums">{formatPrice(valuation.total ?? 0)}</span>
        </span>
      </button>
      {open && (
        <div className="border-t p-2">
          <ValuationBreakdown valuation={valuation} />
        </div>
      )}
    </div>
  );
}

/**
 * Inventory Value panel (docs/SPEC.md §8 M4d): `value_inventory` across a
 * player's list-shape containers (inventory/armor/ender chest/wardrobe/
 * accessories/personal vault -- backpacks/storage are a documented gap, not
 * built this session), sorted descending, unpriced components flagged per
 * item rather than hidden. Reuses `useIgnResolve` rather than duplicating
 * `ProfilePanel`'s IGN/profile-selection logic.
 */
export function InventoryValuePanel() {
  const {
    setSettingsOpen,
    ignInput,
    setIgnInput,
    selectedIgn,
    setSelectedIgn,
    selectedProfileName,
    setSelectedProfileName,
    hasKey,
    tracked,
    resolved,
    profiles,
    trackMutation,
    untrackMutation,
    handleView,
  } = useIgnResolve();

  const navTarget = useUiStore((s) => s.inventoryValueNavTarget);
  const setNavTarget = useUiStore((s) => s.setInventoryValueNavTarget);

  useEffect(() => {
    if (navTarget) {
      setSelectedIgn(navTarget);
      setNavTarget(null);
    }
  }, [navTarget, setSelectedIgn, setNavTarget]);

  const inventoryValue = useQuery({
    queryKey: ["inventory-value", selectedIgn, selectedProfileName],
    queryFn: () => api.getInventoryValue(selectedIgn as string, selectedProfileName),
    enabled: selectedIgn !== null && hasKey && profiles.isSuccess && !!profiles.data?.length,
  });

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-2 border-b px-3 py-2">
        <Package2 className="size-4 text-muted-foreground" />
        <span className="text-sm font-medium text-muted-foreground">Inventory Value</span>
        {inventoryValue.data && (
          <Badge variant="outline" className="ml-auto font-normal text-muted-foreground">
            {formatAge(inventoryValue.data.data_age_seconds)}
          </Badge>
        )}
      </div>

      <div className="flex items-center gap-2 border-b px-3 py-2">
        <Input
          placeholder="Look up a player by IGN..."
          value={ignInput}
          onChange={(e) => setIgnInput(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && handleView()}
          className="h-8"
        />
        <Button size="sm" disabled={!ignInput.trim()} onClick={handleView}>
          View
        </Button>
        <Button
          size="sm"
          variant="outline"
          disabled={!ignInput.trim() || trackMutation.isPending}
          onClick={() => trackMutation.mutate(ignInput.trim())}
        >
          Track
        </Button>
      </div>

      <div className="flex flex-wrap items-center gap-1.5 border-b px-3 py-2">
        {(tracked.data ?? []).map((p) => (
          <div
            key={p.uuid}
            className={cn(
              "group flex items-center gap-1 rounded-sm border px-2 py-1 text-xs",
              selectedIgn === p.ign
                ? "border-primary bg-primary/10"
                : "border-border/70 hover:border-primary",
            )}
          >
            <button type="button" onClick={() => setSelectedIgn(p.ign)}>
              {p.ign}
            </button>
            <button
              type="button"
              onClick={() => untrackMutation.mutate(p.uuid)}
              aria-label={`Stop tracking ${p.ign}`}
              className="text-muted-foreground opacity-0 group-hover:opacity-100"
            >
              <X className="size-3" />
            </button>
          </div>
        ))}
        {!tracked.isError && tracked.data?.length === 0 && (
          <span className="text-xs text-muted-foreground">
            No tracked players yet. Look up an IGN above and track it for quick access.
          </span>
        )}
      </div>

      {selectedIgn === null && (
        <div className="flex flex-1 items-center justify-center px-4 text-center text-xs text-muted-foreground">
          Look up a player above, or select a tracked one, to see their inventory value.
        </div>
      )}

      {selectedIgn !== null && resolved.isLoading && (
        <div className="flex flex-1 items-center justify-center text-xs text-muted-foreground">
          Resolving {selectedIgn}...
        </div>
      )}

      {selectedIgn !== null && resolved.isError && (
        <div className="flex flex-1 items-center justify-center px-4 text-center text-xs text-destructive">
          Couldn&apos;t resolve &quot;{selectedIgn}&quot;: {(resolved.error as Error).message}
        </div>
      )}

      {selectedIgn !== null && !resolved.isLoading && !resolved.isError && resolved.data === null && (
        <div className="flex flex-1 items-center justify-center px-4 text-center text-xs text-muted-foreground">
          No Mojang account named &quot;{selectedIgn}&quot;.
        </div>
      )}

      {selectedIgn !== null && resolved.data && !hasKey && (
        <div className="flex flex-1 flex-col items-center justify-center gap-2 px-6 text-center">
          <p className="text-sm">
            Resolved {resolved.data.ign} to a real Mojang account, but this app needs a Hypixel
            API key to fetch SkyBlock profile data.
          </p>
          <p className="text-xs text-muted-foreground">
            Inventory contents come from a keyed Hypixel endpoint. Add your Developer Dashboard
            key in Settings to see them.
          </p>
          <Button size="sm" onClick={() => setSettingsOpen(true)}>
            Open Settings
          </Button>
        </div>
      )}

      {selectedIgn !== null && resolved.data && hasKey && (
        <>
          {(profiles.data?.length ?? 0) > 1 && (
            <div className="flex flex-wrap gap-1.5 border-b px-3 py-2">
              {profiles.data?.map((p) => (
                <button
                  key={p.profile_id}
                  type="button"
                  onClick={() => setSelectedProfileName(p.cute_name)}
                  className={cn(
                    "rounded-sm border px-2 py-1 text-xs",
                    (selectedProfileName ?? profiles.data?.find((x) => x.selected)?.cute_name) ===
                      p.cute_name
                      ? "border-primary bg-primary/10"
                      : "border-border/70 hover:border-primary",
                  )}
                >
                  {p.cute_name ?? p.profile_id.slice(0, 6)}
                </button>
              ))}
            </div>
          )}

          {profiles.isLoading && (
            <div className="flex flex-1 items-center justify-center text-xs text-muted-foreground">
              Loading profiles...
            </div>
          )}

          {!profiles.isLoading && profiles.data?.length === 0 && (
            <div className="flex flex-1 items-center justify-center px-4 text-center text-xs text-muted-foreground">
              {resolved.data.ign} has no SkyBlock profiles.
            </div>
          )}

          {inventoryValue.isLoading && (
            <div className="flex flex-1 items-center justify-center text-xs text-muted-foreground">
              Valuing inventory...
            </div>
          )}

          {inventoryValue.isError && (
            <div className="flex flex-1 items-center justify-center px-4 text-center text-xs text-destructive">
              Couldn&apos;t load inventory value:{" "}
              {(inventoryValue.error as Error).message}
            </div>
          )}

          {inventoryValue.data && (
            <div className="min-h-0 flex-1 overflow-y-auto p-3">
              {inventoryValue.data.valuations.length === 0 ? (
                <p className="text-center text-xs text-muted-foreground">
                  No items found in this profile&apos;s inventory, armor, ender chest, wardrobe,
                  accessories, or personal vault. (Backpacks and Storage aren&apos;t valued yet
                  -- a known gap, see docs/SPEC.md.)
                </p>
              ) : (
                <div className="flex flex-col gap-1.5">
                  {inventoryValue.data.valuations.map((v, i) => (
                    // eslint-disable-next-line react/no-array-index-key -- ItemValuation has no
                    // stable id; item_label can repeat across stacked/identical items.
                    <ValuationRow key={`${v.item_label ?? "item"}-${i}`} valuation={v} />
                  ))}
                </div>
              )}
            </div>
          )}
        </>
      )}
    </div>
  );
}
