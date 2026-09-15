import { useEffect, useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Bell, CalendarClock, Info, TriangleAlert, X } from "lucide-react";
import { cn } from "cn";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api } from "@/services/api";
import type { ForgeRecipe, Timer } from "@/services/bindings";
import { useUiStore } from "@/store/uiStore";
import { iconSrc } from "@/lib/iconSrc";
import { formatDuration } from "@/panels/forge/format";
import { parseLeadingDuration } from "./parseDuration";

const TIMERS_QUERY_KEY = ["timers"];
const CLOCK_QUERY_KEY = ["skyblock-clock"];
const EVENTS_QUERY_KEY = ["calendar-events"];

/** Countdown/overdue text for a unix-seconds target relative to `now` (also
 * unix seconds) -- shared by both timers and calendar events. */
function formatRemaining(targetAt: number, now: number) {
  const diff = targetAt - now;
  if (diff <= 0) return "now";
  return formatDuration(diff);
}

/** `Timer.meta_json` is opaque JSON, kind-specific (bindings.ts) -- tolerant
 * parse, never throw on a malformed/foreign shape. */
function forgeRecipeId(timer: Timer): string | null {
  if (timer.kind !== "forge" || !timer.meta_json) return null;
  try {
    const meta = JSON.parse(timer.meta_json) as { recipe_id?: unknown };
    return typeof meta.recipe_id === "string" ? meta.recipe_id : null;
  } catch {
    return null;
  }
}

export function TimersPanel() {
  const queryClient = useQueryClient();
  const [now, setNow] = useState(() => Date.now() / 1000);
  const [label, setLabel] = useState("");
  const [durationInput, setDurationInput] = useState("");
  const [repeat, setRepeat] = useState(false);
  const [notify, setNotify] = useState(true);

  const focusTick = useUiStore((s) => s.timersFocusTick);
  const [flash, setFlash] = useState(false);
  useEffect(() => {
    if (focusTick === 0) return;
    setFlash(true);
    const timeout = setTimeout(() => setFlash(false), 800);
    return () => clearTimeout(timeout);
  }, [focusTick]);

  useEffect(() => {
    const interval = setInterval(() => setNow(Date.now() / 1000), 1000);
    return () => clearInterval(interval);
  }, []);

  const timers = useQuery({
    queryKey: TIMERS_QUERY_KEY,
    queryFn: api.listTimers,
    refetchInterval: 5000,
  });

  const hasForgeTimer = (timers.data ?? []).some((t) => t.kind === "forge");
  // Same query key ForgePanel/CommandPalette already populate -- a forge
  // timer's icon comes from the already-cached recipe list, no new fetch.
  const forgeRecipes = useQuery({
    queryKey: ["forge-recipes"],
    queryFn: api.listForgeRecipes,
    enabled: hasForgeTimer,
    staleTime: 5 * 60_000,
  });
  const forgeRecipesById = useMemo(() => {
    const map = new Map<string, ForgeRecipe>();
    for (const r of forgeRecipes.data ?? []) map.set(r.id, r);
    return map;
  }, [forgeRecipes.data]);

  const clock = useQuery({
    queryKey: CLOCK_QUERY_KEY,
    queryFn: api.getSkyblockTime,
    refetchInterval: 30_000,
  });

  const events = useQuery({
    queryKey: EVENTS_QUERY_KEY,
    queryFn: api.listCalendarEvents,
    refetchInterval: 60_000,
  });

  function invalidateTimers() {
    queryClient.invalidateQueries({ queryKey: TIMERS_QUERY_KEY });
  }

  function handleCreateTimer(e: React.FormEvent) {
    e.preventDefault();
    const parsed = parseLeadingDuration(durationInput);
    if (!parsed || !label.trim()) return;
    api
      .createTimer(label.trim(), parsed.seconds, null, repeat ? parsed.seconds : null, notify)
      .then(() => {
        setLabel("");
        setDurationInput("");
        invalidateTimers();
      });
  }

  function handleCancelTimer(id: number) {
    api.cancelTimer(id).then(invalidateTimers);
  }

  function handleDismissTimer(id: number) {
    api.dismissTimer(id).then(invalidateTimers);
  }

  function handleToggleEvent(id: string, enabled: boolean) {
    api
      .setCalendarEventEnabled(id, enabled)
      .then(() => queryClient.invalidateQueries({ queryKey: EVENTS_QUERY_KEY }));
  }

  return (
    <div
      className={cn("flex h-full flex-col transition-colors", flash && "bg-primary/10")}
    >
      <div className="flex items-center gap-2 border-b px-3 py-2">
        <CalendarClock className="size-4 text-muted-foreground" />
        <span className="text-sm font-medium text-muted-foreground">Timers</span>
        {clock.data && (
          <Badge variant="outline" className="ml-auto font-normal text-muted-foreground">
            Year {clock.data.year}, {clock.data.month_name} {clock.data.day} —{" "}
            {String(clock.data.hour).padStart(2, "0")}:{String(clock.data.minute).padStart(2, "0")}
          </Badge>
        )}
      </div>

      <form onSubmit={handleCreateTimer} className="flex flex-wrap items-center gap-2 border-b px-3 py-2">
        <Input
          placeholder="Label (e.g. cookie buff)"
          value={label}
          onChange={(e) => setLabel(e.target.value)}
          className="h-7 flex-1 min-w-32"
        />
        <Input
          placeholder="45m / 1h30m"
          value={durationInput}
          onChange={(e) => setDurationInput(e.target.value)}
          className="h-7 w-28"
        />
        <label className="flex items-center gap-1 text-xs text-muted-foreground">
          <input
            type="checkbox"
            checked={repeat}
            onChange={(e) => setRepeat(e.target.checked)}
            className="size-3.5 accent-primary"
          />
          repeat
        </label>
        <label className="flex items-center gap-1 text-xs text-muted-foreground">
          <input
            type="checkbox"
            checked={notify}
            onChange={(e) => setNotify(e.target.checked)}
            className="size-3.5 accent-primary"
          />
          notify
        </label>
        <Button type="submit" size="sm" disabled={!parseLeadingDuration(durationInput) || !label.trim()}>
          Start
        </Button>
      </form>

      <div className="flex-1 overflow-y-auto">
        <div className="px-3 py-2">
          <div className="mb-1 text-xs font-medium text-muted-foreground">Active timers</div>
          {(timers.data ?? []).length === 0 ? (
            <div className="py-2 text-xs text-muted-foreground">No active timers.</div>
          ) : (
            <ul className="space-y-1">
              {(timers.data ?? []).map((t) => {
                const recipeId = forgeRecipeId(t);
                const icon = recipeId ? iconSrc(forgeRecipesById.get(recipeId)?.icon_path ?? null) : null;
                const fired = t.fired_at != null;
                return (
                <li
                  key={t.id}
                  className={cn(
                    "flex items-center gap-2 rounded-sm border px-2 py-1 text-xs",
                    fired ? "border-primary/60 bg-primary/10" : "border-border/50",
                  )}
                >
                  <Badge variant="outline" className="font-normal capitalize text-muted-foreground">
                    {t.kind}
                  </Badge>
                  {icon ? (
                    <img src={icon} alt="" className="size-4 shrink-0 [image-rendering:pixelated]" />
                  ) : null}
                  <span className="min-w-0 flex-1 truncate font-medium">{t.label}</span>
                  {fired ? (
                    <span className="flex items-center gap-1 font-medium text-primary">
                      <Bell className="size-3.5" />
                      Done
                    </span>
                  ) : (
                    <span className="tabular-nums text-muted-foreground">
                      {formatRemaining(t.target_at ?? 0, now)}
                    </span>
                  )}
                  {t.repeat_secs ? (
                    <span className="text-muted-foreground" title="Repeats">
                      ↻
                    </span>
                  ) : null}
                  {fired ? (
                    <Button
                      variant="secondary"
                      size="sm"
                      className="h-6 px-2 text-xs"
                      onClick={() => handleDismissTimer(t.id)}
                    >
                      Dismiss
                    </Button>
                  ) : (
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      onClick={() => handleCancelTimer(t.id)}
                      aria-label="Cancel timer"
                    >
                      <X className="size-3.5" />
                    </Button>
                  )}
                </li>
                );
              })}
            </ul>
          )}
        </div>

        <div className="border-t px-3 py-2">
          <div className="mb-1 text-xs font-medium text-muted-foreground">SkyBlock calendar</div>
          {(events.data ?? []).length === 0 ? (
            <div className="py-2 text-xs text-muted-foreground">No calendar events loaded.</div>
          ) : (
            <ul className="space-y-1">
              {(events.data ?? []).map((ev) => {
                const startsAt = ev.starts_at ?? 0;
                const ongoing = startsAt <= now && now < (ev.ends_at ?? 0);
                return (
                  <li
                    key={ev.id}
                    className={cn(
                      "flex items-center gap-2 rounded-sm border border-border/50 px-2 py-1 text-xs",
                      !ev.enabled && "opacity-50",
                    )}
                  >
                    <span className="min-w-0 flex-1 truncate font-medium">{ev.name}</span>
                    {ev.ui_note && (
                      <span title={ev.ui_note} className="shrink-0">
                        <Info
                          className="size-3.5 text-muted-foreground"
                          aria-label="scope note"
                        />
                      </span>
                    )}
                    {ev.provisional && (
                      <TriangleAlert
                        className="size-3.5 text-amber-500"
                        aria-label="unverified schedule"
                      />
                    )}
                    <span className="tabular-nums text-muted-foreground">
                      {ev.enabled ? (ongoing ? "ongoing" : `in ${formatRemaining(startsAt, now)}`) : "—"}
                    </span>
                    <Button
                      variant="ghost"
                      size="sm"
                      className="h-6 px-2 text-xs"
                      onClick={() => handleToggleEvent(ev.id, !ev.enabled)}
                    >
                      {ev.enabled ? "Enabled" : "Disabled"}
                    </Button>
                  </li>
                );
              })}
            </ul>
          )}
        </div>
      </div>
    </div>
  );
}
