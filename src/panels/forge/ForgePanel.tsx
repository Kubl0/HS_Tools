import { Fragment, useEffect, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ChevronDown, ChevronRight, Flame, Timer, TriangleAlert } from "lucide-react";
import { cn } from "cn";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { ScrollArea } from "@/components/ui/scroll-area";
import { api } from "@/services/api";
import type { ForgeRecipe } from "@/services/bindings";
import { useUiStore } from "@/store/uiStore";
import { iconSrc } from "@/lib/iconSrc";
import { BazaarDetailPane } from "@/panels/bazaar/BazaarDetailPane";
import { formatAge, formatPrice } from "@/panels/bazaar/format";
import { formatDuration, formatHotm } from "./format";

const SETTINGS_STATUS_KEY = ["settings-status"];
const SLOT_SAVE_DEBOUNCE_MS = 500;

interface Row {
  recipeId: string;
  outputItem: string;
  outputName: string;
  iconPath: string | null;
  inputCost: number | null;
  outputInstant: number | null;
  outputOrder: number | null;
  marginInstant: number | null;
  marginOrder: number | null;
  durationSecs: number | null;
  durationVerified: boolean;
  coinsPerHourInstant: number | null;
  coinsPerHourOrder: number | null;
  unlockHotm: number | null;
  hotmNote: string | null;
  dataAgeSeconds: number | null;
  inputs: { itemId: string; name: string; qty: number; iconPath: string | null }[];
}

function moneyCell(value: number | null) {
  if (value === null) return <span className="text-muted-foreground">—</span>;
  return <span className={cn(value < 0 && "text-destructive")}>{formatPrice(value)}</span>;
}

export function ForgePanel() {
  const queryClient = useQueryClient();
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [slotCount, setSlotCount] = useState<number | "">("");

  const forgeNavTarget = useUiStore((s) => s.forgeNavTarget);
  const setForgeNavTarget = useUiStore((s) => s.setForgeNavTarget);
  const [highlightedId, setHighlightedId] = useState<string | null>(null);

  const settings = useQuery({ queryKey: SETTINGS_STATUS_KEY, queryFn: api.getSettingsStatus });
  const quickForgeLevel = settings.data?.quick_forge_level ?? 0;

  useEffect(() => {
    if (settings.data && slotCount === "") {
      setSlotCount(settings.data.forge_slot_count || "");
    }
    // Only seed from the server once, on first load -- afterward the input is
    // the source of truth so typing isn't clobbered by a background refetch.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [settings.data]);

  useEffect(() => {
    if (forgeNavTarget) {
      setHighlightedId(forgeNavTarget);
      setExpandedId(forgeNavTarget);
      setForgeNavTarget(null);
    }
  }, [forgeNavTarget, setForgeNavTarget]);

  useEffect(() => {
    if (slotCount === "") return;
    const timeout = setTimeout(() => {
      api.setForgeSlotCount(slotCount).then(() => {
        queryClient.invalidateQueries({ queryKey: SETTINGS_STATUS_KEY });
      });
    }, SLOT_SAVE_DEBOUNCE_MS);
    return () => clearTimeout(timeout);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [slotCount]);

  const recipes = useQuery({
    queryKey: ["forge-recipes"],
    queryFn: api.listForgeRecipes,
    staleTime: 5 * 60_000, // recipe structure only changes on NEU-REPO sync
  });

  const ranked = useQuery({
    queryKey: ["forge-ranked", quickForgeLevel],
    queryFn: () => api.rankForgeProfits(quickForgeLevel, null),
    enabled: settings.isSuccess,
    refetchInterval: 60_000, // ingredient/output prices move with the bazaar
  });

  const recipesById = useMemo(() => {
    const map = new Map<string, ForgeRecipe>();
    for (const r of recipes.data ?? []) map.set(r.id, r);
    return map;
  }, [recipes.data]);

  const rows: Row[] = (ranked.data ?? []).map((p) => {
    const recipe = recipesById.get(p.recipe_id);
    return {
      recipeId: p.recipe_id,
      outputItem: p.output_item,
      outputName: p.output_name,
      iconPath: p.icon_path,
      inputCost: p.input_cost,
      outputInstant: p.output_value_instant,
      outputOrder: p.output_value_order,
      marginInstant: p.margin_instant,
      marginOrder: p.margin_order,
      durationSecs: p.duration_secs,
      durationVerified: p.duration_verified,
      coinsPerHourInstant: p.coins_per_hour_instant,
      coinsPerHourOrder: p.coins_per_hour_order,
      unlockHotm: recipe?.unlock_hotm ?? null,
      hotmNote: recipe?.hotm_note ?? null,
      dataAgeSeconds: p.data_age_seconds,
      inputs: (recipe?.inputs ?? []).map((i) => ({
        itemId: i.item_id,
        name: i.name,
        qty: i.qty,
        iconPath: i.icon_path,
      })),
    };
  });

  function handleStartForgeTimer(recipeId: string) {
    api.createForgeTimer(recipeId, quickForgeLevel).then(() => {
      queryClient.invalidateQueries({ queryKey: ["timers"] });
    });
  }

  const expandedOutputItem = rows.find((r) => r.recipeId === expandedId)?.outputItem ?? null;

  const slots = typeof slotCount === "number" ? slotCount : 0;
  const startNow = rows.slice(0, Math.max(slots, 0));
  const anyUnverified = rows.some((r) => !r.durationVerified);
  const freshestAge =
    rows.length > 0
      ? Math.min(...rows.filter((r) => r.dataAgeSeconds !== null).map((r) => r.dataAgeSeconds!))
      : null;

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center justify-between gap-2 border-b px-3 py-2">
        <div className="flex items-center gap-2">
          <Flame className="size-4 text-muted-foreground" />
          <span className="text-sm font-medium text-muted-foreground">Forge</span>
          <Badge variant="outline" className="font-normal text-muted-foreground">
            Quick Forge Lv. {quickForgeLevel}
          </Badge>
          {anyUnverified && (
            <span
              className="inline-flex items-center gap-1 text-xs text-amber-500"
              title="Some durations aren't verified against the game or wiki -- see docs/FORGE_DATA.md. Coins/hour below them is an estimate, not a fact."
            >
              <TriangleAlert className="size-3.5" />
              unverified durations
            </span>
          )}
        </div>
        {freshestAge !== null && (
          <Badge variant="outline" className="font-normal text-muted-foreground">
            {formatAge(freshestAge)}
          </Badge>
        )}
      </div>

      <div className="flex items-center gap-3 border-b px-3 py-2">
        <Label htmlFor="forge-slots" className="text-xs text-muted-foreground">
          Forge slots
        </Label>
        <Input
          id="forge-slots"
          type="number"
          min={0}
          max={7}
          className="h-7 w-16"
          value={slotCount}
          onChange={(e) => setSlotCount(e.target.value === "" ? "" : Number(e.target.value))}
        />
        {slots > 0 && (
          <span className="text-xs text-muted-foreground">
            Start now: highlighting the top {slots} row{slots === 1 ? "" : "s"} below.
          </span>
        )}
      </div>

      {slots > 0 && startNow.length > 0 && (
        <div className="flex flex-wrap gap-2 border-b bg-muted/20 px-3 py-2">
          {startNow.map((row) => {
            const icon = iconSrc(row.iconPath);
            return (
              <button
                key={row.recipeId}
                type="button"
                onClick={() => setExpandedId(row.recipeId)}
                title={row.outputName}
                className="flex items-center gap-1.5 rounded-sm border border-border/70 bg-background px-2 py-1 text-xs hover:border-primary"
              >
                {icon ? (
                  <img src={icon} alt="" className="size-4 [image-rendering:pixelated]" />
                ) : null}
                <span className="max-w-28 truncate">{row.outputName}</span>
              </button>
            );
          })}
        </div>
      )}

      <ResizablePanelGroup orientation="horizontal" className="min-h-0 flex-1">
        <ResizablePanel id="forge-table" minSize="30">
        <ScrollArea className="h-full">
          <table className="w-full text-xs">
            <thead className="sticky top-0 bg-background">
              <tr className="border-b text-muted-foreground">
                <th className="px-2 py-1.5 text-left font-medium">Item</th>
                <th className="px-2 py-1.5 text-right font-medium">Duration</th>
                <th className="px-2 py-1.5 text-right font-medium">Input cost</th>
                <th className="px-2 py-1.5 text-right font-medium">Output (instant / order)</th>
                <th className="px-2 py-1.5 text-right font-medium">Margin (instant / order)</th>
                <th className="px-2 py-1.5 text-right font-medium">Coins/hr (instant / order)</th>
                <th className="px-2 py-1.5 text-right font-medium">HotM</th>
                <th className="px-2 py-1.5 text-right font-medium"></th>
              </tr>
            </thead>
            <tbody>
              {ranked.isLoading && (
                <tr>
                  <td colSpan={8} className="px-2 py-4 text-center text-muted-foreground">
                    Loading...
                  </td>
                </tr>
              )}
              {!ranked.isLoading && rows.length === 0 && (
                <tr>
                  <td colSpan={8} className="px-2 py-4 text-center text-muted-foreground">
                    No forge recipes yet -- run a NEU-REPO sync.
                  </td>
                </tr>
              )}
              {rows.map((row, index) => {
                const icon = iconSrc(row.iconPath);
                const expanded = expandedId === row.recipeId;
                const startingNow = slots > 0 && index < slots;
                return (
                  <Fragment key={row.recipeId}>
                    <tr
                      onClick={() => setExpandedId(expanded ? null : row.recipeId)}
                      className={cn(
                        "cursor-pointer border-b border-border/50 hover:bg-muted",
                        highlightedId === row.recipeId && "bg-primary/10",
                        startingNow && "bg-emerald-500/5",
                      )}
                    >
                      <td className="px-2 py-1">
                        <div className="flex items-center gap-1.5">
                          {expanded ? (
                            <ChevronDown className="size-3 shrink-0 text-muted-foreground" />
                          ) : (
                            <ChevronRight className="size-3 shrink-0 text-muted-foreground" />
                          )}
                          {icon ? (
                            <img
                              src={icon}
                              alt=""
                              className="size-4 shrink-0 [image-rendering:pixelated]"
                            />
                          ) : null}
                          <span className="font-medium">{row.outputName}</span>
                        </div>
                      </td>
                      <td className="px-2 py-1 text-right tabular-nums">
                        <span className="inline-flex items-center gap-1">
                          {!row.durationVerified && (
                            <TriangleAlert
                              className="size-3 text-amber-500"
                              aria-label="unverified duration"
                            />
                          )}
                          {row.durationSecs !== null ? formatDuration(row.durationSecs) : "—"}
                        </span>
                      </td>
                      <td className="px-2 py-1 text-right tabular-nums">
                        {moneyCell(row.inputCost)}
                      </td>
                      <td className="px-2 py-1 text-right tabular-nums">
                        {moneyCell(row.outputInstant)} / {moneyCell(row.outputOrder)}
                      </td>
                      <td className="px-2 py-1 text-right tabular-nums">
                        {moneyCell(row.marginInstant)} / {moneyCell(row.marginOrder)}
                      </td>
                      <td className="px-2 py-1 text-right font-medium tabular-nums">
                        {moneyCell(row.coinsPerHourInstant)} / {moneyCell(row.coinsPerHourOrder)}
                      </td>
                      <td className="px-2 py-1 text-right tabular-nums text-muted-foreground">
                        {row.unlockHotm !== null ? (
                          <span title={row.hotmNote ?? undefined}>
                            {formatHotm(row.unlockHotm)}
                            {row.hotmNote ? "*" : ""}
                          </span>
                        ) : (
                          "—"
                        )}
                      </td>
                      <td className="px-2 py-1 text-right">
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          title="Start a timer for this recipe"
                          onClick={(e) => {
                            e.stopPropagation();
                            handleStartForgeTimer(row.recipeId);
                          }}
                        >
                          <Timer className="size-3.5" />
                        </Button>
                      </td>
                    </tr>
                    {expanded && (
                      <tr className="border-b border-border/50 bg-muted/10">
                        <td colSpan={8} className="px-4 py-2">
                          {row.inputs.length === 0 ? (
                            <span className="text-muted-foreground">No ingredients listed.</span>
                          ) : (
                            <div className="flex flex-wrap gap-3">
                              {row.inputs.map((ing) => {
                                const ingIcon = iconSrc(ing.iconPath);
                                return (
                                  <div key={ing.itemId} className="flex items-center gap-1.5">
                                    {ingIcon ? (
                                      <img
                                        src={ingIcon}
                                        alt=""
                                        className="size-4 [image-rendering:pixelated]"
                                      />
                                    ) : null}
                                    <span>
                                      {ing.qty}× {ing.name}
                                    </span>
                                  </div>
                                );
                              })}
                            </div>
                          )}
                          {row.hotmNote && (
                            <div className="mt-1 text-muted-foreground">
                              Requires: {row.hotmNote}
                            </div>
                          )}
                        </td>
                      </tr>
                    )}
                  </Fragment>
                );
              })}
            </tbody>
          </table>
        </ScrollArea>
      </ResizablePanel>
        {expandedId && expandedOutputItem && (
          <>
            <ResizableHandle withHandle />
            <ResizablePanel id="forge-bazaar-detail" minSize="25">
              <BazaarDetailPane productId={expandedOutputItem} />
            </ResizablePanel>
          </>
        )}
      </ResizablePanelGroup>
    </div>
  );
}
