import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "@/services/api";
import { useUiStore } from "@/store/uiStore";

const SETTINGS_STATUS_KEY = ["settings-status"];

/**
 * IGN lookup + tracked-player + profile-selection state, shared by
 * `ProfilePanel` and `InventoryValuePanel` (M4d) so the two don't diverge on
 * what's otherwise identical logic: resolve an IGN via Mojang (keyless),
 * list a tracked-player shortlist, and (once a Hypixel key exists) list
 * that player's SkyBlock profiles to pick from. Each panel still owns its
 * own final data query (`getProfile` vs. `getInventoryValue`) — this hook
 * stops at `profiles`, the last step both panels share.
 */
export function useIgnResolve() {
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

  return {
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
  };
}
