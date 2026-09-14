import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Info,
  Mountain,
  Package,
  Skull,
  Sparkles,
  Swords,
  User,
  X,
} from "lucide-react";
import { cn } from "cn";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api } from "@/services/api";
import { useUiStore } from "@/store/uiStore";
import { formatAge, formatCount } from "@/panels/bazaar/format";
import type {
  CollectionsSummary,
  DungeonsSummary,
  HotmSummary,
  ProfileRef,
  SkillsSummary,
  SlayersSummary,
} from "@/services/bindings";

const SETTINGS_STATUS_KEY = ["settings-status"];

function SectionCard({
  title,
  icon: Icon,
  children,
}: {
  title: string;
  icon: React.ComponentType<{ className?: string }>;
  children: React.ReactNode;
}) {
  return (
    <div className="rounded-md border border-border/60 p-3">
      <div className="mb-2 flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
        <Icon className="size-3.5" />
        {title}
      </div>
      {children}
    </div>
  );
}

function DisabledNotice({ label }: { label: string }) {
  return (
    <p className="text-xs text-muted-foreground">
      This player has turned off the {label} API in their SkyBlock settings, so this
      section has no data to show.
    </p>
  );
}

function XpGrid({ rows }: { rows: { label: string; xp: number | null }[] }) {
  return (
    <div className="grid grid-cols-2 gap-x-4 gap-y-1 sm:grid-cols-3">
      {rows.map((r) => (
        <div key={r.label} className="flex items-center justify-between gap-2 text-xs">
          <span className="text-muted-foreground">{r.label}</span>
          <span className="tabular-nums">{formatCount(r.xp ?? 0)} XP</span>
        </div>
      ))}
    </div>
  );
}

function SkillsSection({ skills }: { skills: SkillsSummary | null }) {
  return (
    <SectionCard title="Skills" icon={Sparkles}>
      {skills ? (
        <XpGrid
          rows={[
            { label: "Farming", xp: skills.farming.xp },
            { label: "Mining", xp: skills.mining.xp },
            { label: "Combat", xp: skills.combat.xp },
            { label: "Foraging", xp: skills.foraging.xp },
            { label: "Fishing", xp: skills.fishing.xp },
            { label: "Enchanting", xp: skills.enchanting.xp },
            { label: "Alchemy", xp: skills.alchemy.xp },
            { label: "Taming", xp: skills.taming.xp },
            { label: "Carpentry", xp: skills.carpentry.xp },
            { label: "Runecrafting", xp: skills.runecrafting.xp },
            { label: "Social", xp: skills.social.xp },
          ]}
        />
      ) : (
        <DisabledNotice label="Skills" />
      )}
    </SectionCard>
  );
}

function SlayersSection({ slayers }: { slayers: SlayersSummary | null }) {
  return (
    <SectionCard title="Slayers" icon={Swords}>
      {slayers ? (
        <XpGrid
          rows={[
            { label: "Revenant", xp: slayers.zombie.xp },
            { label: "Tarantula", xp: slayers.spider.xp },
            { label: "Sven", xp: slayers.wolf.xp },
            { label: "Voidgloom", xp: slayers.enderman.xp },
            { label: "Inferno", xp: slayers.blaze.xp },
            { label: "Riftstalker", xp: slayers.vampire.xp },
          ]}
        />
      ) : (
        // Unlike Skills/Collections, Hypixel has no documented in-game
        // toggle for slayer data specifically -- a missing/empty `slayer`
        // section here more likely means the parser's schema guess is
        // wrong (see services/profile.rs's module doc comment) than a
        // privacy setting. Don't claim a specific cause we haven't
        // confirmed.
        <p className="text-xs text-muted-foreground">No slayer data for this profile.</p>
      )}
    </SectionCard>
  );
}

function DungeonsSection({ dungeons }: { dungeons: DungeonsSummary | null }) {
  return (
    <SectionCard title="Dungeons" icon={Skull}>
      {dungeons ? (
        <div className="flex flex-col gap-2">
          <XpGrid rows={[{ label: "Catacombs", xp: dungeons.catacombs_xp }]} />
          <XpGrid
            rows={[
              { label: "Healer", xp: dungeons.classes_xp.healer },
              { label: "Mage", xp: dungeons.classes_xp.mage },
              { label: "Berserk", xp: dungeons.classes_xp.berserk },
              { label: "Archer", xp: dungeons.classes_xp.archer },
              { label: "Tank", xp: dungeons.classes_xp.tank },
            ]}
          />
          {dungeons.selected_class && (
            <p className="text-xs text-muted-foreground">
              Playing as {dungeons.selected_class}.
            </p>
          )}
        </div>
      ) : (
        <p className="text-xs text-muted-foreground">No dungeon data for this profile.</p>
      )}
    </SectionCard>
  );
}

function CollectionsSection({ collections }: { collections: CollectionsSummary | null }) {
  const entries = collections
    ? Object.entries(collections.amounts)
        .map(([id, amount]) => ({ id, amount: amount ?? 0 }))
        .sort((a, b) => b.amount - a.amount)
    : [];
  return (
    <SectionCard title="Collections" icon={Package}>
      {!collections ? (
        <DisabledNotice label="Collections" />
      ) : entries.length === 0 ? (
        <p className="text-xs text-muted-foreground">No collection data for this profile.</p>
      ) : (
        <>
          <div className="flex max-h-40 flex-col gap-1 overflow-y-auto">
            {entries.map((e) => (
              <div key={e.id} className="flex items-center justify-between gap-2 text-xs">
                <span className="truncate text-muted-foreground">{e.id}</span>
                <span className="tabular-nums">{formatCount(e.amount)}</span>
              </div>
            ))}
          </div>
          <p className="mt-2 text-[11px] text-muted-foreground/70">
            Raw collected amounts. Collection tiers aren&apos;t calculated yet.
          </p>
        </>
      )}
    </SectionCard>
  );
}

function HotmSection({ hotm }: { hotm: HotmSummary | null }) {
  const nodes = hotm ? Object.entries(hotm.nodes).sort((a, b) => b[1] - a[1]) : [];
  return (
    <SectionCard title="Heart of the Mountain" icon={Mountain}>
      {!hotm ? (
        <p className="text-xs text-muted-foreground">No mining data for this profile.</p>
      ) : (
        <>
          <XpGrid rows={[{ label: "Experience", xp: hotm.experience }]} />
          <div className="mt-1 grid grid-cols-2 gap-x-4 gap-y-1 sm:grid-cols-3">
            <div className="flex items-center justify-between gap-2 text-xs">
              <span className="text-muted-foreground">Tokens available</span>
              <span className="tabular-nums">{hotm.tokens_available ?? "—"}</span>
            </div>
            <div className="flex items-center justify-between gap-2 text-xs">
              <span className="text-muted-foreground">Mithril powder</span>
              <span className="tabular-nums">
                {hotm.powder_mithril !== null ? formatCount(hotm.powder_mithril) : "—"}
              </span>
            </div>
            <div className="flex items-center justify-between gap-2 text-xs">
              <span className="text-muted-foreground">Gemstone powder</span>
              <span className="tabular-nums">
                {hotm.powder_gemstone !== null ? formatCount(hotm.powder_gemstone) : "—"}
              </span>
            </div>
            <div className="flex items-center justify-between gap-2 text-xs">
              <span className="text-muted-foreground">Glacite powder</span>
              <span className="tabular-nums">
                {hotm.powder_glacite !== null ? formatCount(hotm.powder_glacite) : "—"}
              </span>
            </div>
          </div>
          {nodes.length > 0 && (
            <div className="mt-2 flex flex-wrap gap-1.5">
              {nodes.map(([id, level]) => (
                <Badge key={id} variant="outline" className="font-normal text-muted-foreground">
                  {id} <span className="ml-1">Lv. {level}</span>
                </Badge>
              ))}
            </div>
          )}
          <p className="mt-2 text-[11px] text-muted-foreground/70">
            Raw perk levels. Node names and effects aren&apos;t mapped to the HotM tree yet.
          </p>
        </>
      )}
    </SectionCard>
  );
}

function ProfileSwitcher({
  profiles,
  selected,
  onSelect,
}: {
  profiles: ProfileRef[];
  selected: string | null;
  onSelect: (cuteName: string | null) => void;
}) {
  if (profiles.length <= 1) return null;
  const activeName = selected ?? profiles.find((p) => p.selected)?.cute_name ?? null;
  return (
    <div className="flex flex-wrap gap-1.5 border-b px-3 py-2">
      {profiles.map((p) => (
        <button
          key={p.profile_id}
          type="button"
          onClick={() => onSelect(p.cute_name)}
          className={cn(
            "rounded-sm border px-2 py-1 text-xs",
            activeName === p.cute_name
              ? "border-primary bg-primary/10"
              : "border-border/70 hover:border-primary",
          )}
        >
          {p.cute_name ?? p.profile_id.slice(0, 6)}
          {p.selected && <span className="ml-1 text-muted-foreground">(active in-game)</span>}
        </button>
      ))}
    </div>
  );
}

export function ProfilePanel() {
  const setSettingsOpen = useUiStore((s) => s.setSettingsOpen);
  const queryClient = useQueryClient();

  const [ignInput, setIgnInput] = useState("");
  const [selectedIgn, setSelectedIgn] = useState<string | null>(null);
  const [selectedProfileName, setSelectedProfileName] = useState<string | null>(null);

  const settingsStatus = useQuery({
    queryKey: SETTINGS_STATUS_KEY,
    queryFn: api.getSettingsStatus,
  });
  const hasKey = settingsStatus.data?.hypixel_api_key_set ?? false;

  const tracked = useQuery({ queryKey: ["tracked-players"], queryFn: api.listTrackedPlayers });

  const resolved = useQuery({
    queryKey: ["resolve-player", selectedIgn],
    queryFn: () => api.resolvePlayer(selectedIgn as string),
    enabled: selectedIgn !== null,
  });

  const profiles = useQuery({
    queryKey: ["list-profiles", selectedIgn],
    queryFn: () => api.listProfiles(selectedIgn as string),
    enabled: selectedIgn !== null && hasKey && resolved.data !== null && resolved.data !== undefined,
  });

  useEffect(() => {
    setSelectedProfileName(null);
  }, [selectedIgn]);

  const summary = useQuery({
    queryKey: ["profile-summary", selectedIgn, selectedProfileName],
    queryFn: () => api.getProfile(selectedIgn as string, selectedProfileName),
    // Waits on `profiles` rather than firing in parallel with it -- both
    // would otherwise independently race to fetch/refresh the same
    // player's cached profiles on a TTL miss, doubling a live Hypixel call
    // that costs limited rate-limit budget for no benefit (the second call
    // needs the same fetch the first one already triggers).
    enabled: selectedIgn !== null && hasKey && profiles.isSuccess && !!profiles.data?.length,
  });

  const trackMutation = useMutation({
    mutationFn: (ign: string) => api.trackPlayer(ign),
    onSuccess: (player) => {
      queryClient.invalidateQueries({ queryKey: ["tracked-players"] });
      if (player) {
        setSelectedIgn(player.ign);
        setIgnInput("");
      }
    },
  });

  const untrackMutation = useMutation({
    mutationFn: (uuid: string) => api.untrackPlayer(uuid),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["tracked-players"] }),
  });

  function handleView() {
    const trimmed = ignInput.trim();
    if (trimmed) setSelectedIgn(trimmed);
  }

  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-2 border-b px-3 py-2">
        <User className="size-4 text-muted-foreground" />
        <span className="text-sm font-medium text-muted-foreground">Profile</span>
        {summary.data && (
          <Badge variant="outline" className="ml-auto font-normal text-muted-foreground">
            {formatAge(summary.data.data_age_seconds)}
          </Badge>
        )}
      </div>

      <div className="flex items-center gap-2 border-b bg-muted/10 px-3 py-1.5 text-xs text-muted-foreground">
        <Info className="size-3.5 shrink-0" />
        Showing raw XP and raw collection/perk amounts. Level and tier calculations are a
        planned follow-up, not built yet.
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
        {tracked.isError && (
          <span className="text-xs text-destructive">
            Couldn&apos;t load tracked players: {(tracked.error as Error).message}
          </span>
        )}
        {!tracked.isError && tracked.data?.length === 0 && (
          <span className="text-xs text-muted-foreground">
            No tracked players yet. Look up an IGN above and track it for quick access.
          </span>
        )}
      </div>

      {selectedIgn === null && (
        <div className="flex flex-1 items-center justify-center px-4 text-center text-xs text-muted-foreground">
          Look up a player above, or select a tracked one, to see their profile.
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
            Resolved {resolved.data.ign} to a real Mojang account, but this app needs a
            Hypixel API key to fetch SkyBlock profile data.
          </p>
          <p className="text-xs text-muted-foreground">
            Skills, slayers, dungeons, collections, and Heart of the Mountain all come from a
            keyed Hypixel endpoint. Add your Developer Dashboard key in Settings to see them.
          </p>
          <Button size="sm" onClick={() => setSettingsOpen(true)}>
            Open Settings
          </Button>
        </div>
      )}

      {selectedIgn !== null && resolved.data && hasKey && (
        <>
          <ProfileSwitcher
            profiles={profiles.data ?? []}
            selected={selectedProfileName}
            onSelect={setSelectedProfileName}
          />

          {profiles.isLoading && (
            <div className="flex flex-1 items-center justify-center text-xs text-muted-foreground">
              Loading profiles...
            </div>
          )}

          {profiles.isError && (
            <div className="flex flex-1 items-center justify-center px-4 text-center text-xs text-destructive">
              Couldn&apos;t load profiles: {(profiles.error as Error).message}
            </div>
          )}

          {!profiles.isLoading && !profiles.isError && profiles.data?.length === 0 && (
            <div className="flex flex-1 items-center justify-center px-4 text-center text-xs text-muted-foreground">
              {resolved.data.ign} has no SkyBlock profiles.
            </div>
          )}

          {summary.isLoading && (
            <div className="flex flex-1 items-center justify-center text-xs text-muted-foreground">
              Loading profile...
            </div>
          )}

          {summary.isError && (
            <div className="flex flex-1 items-center justify-center px-4 text-center text-xs text-destructive">
              Couldn&apos;t load profile data: {(summary.error as Error).message}
            </div>
          )}

          {!summary.isLoading && !summary.isError && !!profiles.data?.length && summary.data === null && (
            <div className="flex flex-1 items-center justify-center px-4 text-center text-xs text-muted-foreground">
              No profile data to show.
            </div>
          )}

          {summary.data && (
            <div className="min-h-0 flex-1 overflow-y-auto p-3">
              <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
                <SkillsSection skills={summary.data.skills} />
                <SlayersSection slayers={summary.data.slayers} />
                <DungeonsSection dungeons={summary.data.dungeons} />
                <CollectionsSection collections={summary.data.collections} />
                <HotmSection hotm={summary.data.hotm} />
              </div>
            </div>
          )}
        </>
      )}
    </div>
  );
}
