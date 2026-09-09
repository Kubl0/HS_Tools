import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Badge } from "@/components/ui/badge";
import { Separator } from "@/components/ui/separator";
import { useUiStore } from "@/store/uiStore";
import { api } from "@/services/api";

const SETTINGS_STATUS_KEY = ["settings-status"];

export function SettingsDialog() {
  const open = useUiStore((s) => s.settingsOpen);
  const setOpen = useUiStore((s) => s.setSettingsOpen);
  const queryClient = useQueryClient();

  const status = useQuery({
    queryKey: SETTINGS_STATUS_KEY,
    queryFn: api.getSettingsStatus,
    enabled: open,
  });

  const [hypixelKey, setHypixelKey] = useState("");
  const [coflnetToken, setCoflnetToken] = useState("");
  const [defaultIgn, setDefaultIgn] = useState("");

  useEffect(() => {
    if (status.data) {
      setDefaultIgn(status.data.default_ign ?? "");
    }
  }, [status.data]);

  function invalidateStatus() {
    queryClient.invalidateQueries({ queryKey: SETTINGS_STATUS_KEY });
  }

  const saveHypixelKey = useMutation({
    mutationFn: () => api.setHypixelApiKey(hypixelKey),
    onSuccess: () => {
      setHypixelKey("");
      invalidateStatus();
    },
  });

  const clearHypixelKey = useMutation({
    mutationFn: api.clearHypixelApiKey,
    onSuccess: invalidateStatus,
  });

  const saveCoflnetToken = useMutation({
    mutationFn: () => api.setCoflnetToken(coflnetToken),
    onSuccess: () => {
      setCoflnetToken("");
      invalidateStatus();
    },
  });

  const clearCoflnetToken = useMutation({
    mutationFn: api.clearCoflnetToken,
    onSuccess: invalidateStatus,
  });

  const saveDefaultIgn = useMutation({
    mutationFn: () => api.setDefaultIgn(defaultIgn),
    onSuccess: invalidateStatus,
  });

  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Settings</DialogTitle>
          <DialogDescription>
            API keys are stored in your OS keychain, never on disk.
          </DialogDescription>
        </DialogHeader>

        <div className="flex flex-col gap-4">
          <div className="flex flex-col gap-2">
            <div className="flex items-center justify-between">
              <Label htmlFor="hypixel-key">Hypixel API key</Label>
              {status.data?.hypixel_api_key_set && (
                <Badge variant="secondary">configured</Badge>
              )}
            </div>
            <div className="flex gap-2">
              <Input
                id="hypixel-key"
                type="password"
                placeholder={
                  status.data?.hypixel_api_key_set ? "••••••••••••" : "Paste your API key"
                }
                value={hypixelKey}
                onChange={(e) => setHypixelKey(e.target.value)}
              />
              <Button
                size="sm"
                disabled={!hypixelKey || saveHypixelKey.isPending}
                onClick={() => saveHypixelKey.mutate()}
              >
                {saveHypixelKey.isPending ? "Saving..." : "Save"}
              </Button>
              {status.data?.hypixel_api_key_set && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={clearHypixelKey.isPending}
                  onClick={() => clearHypixelKey.mutate()}
                >
                  Clear
                </Button>
              )}
            </div>
            {(saveHypixelKey.isError || clearHypixelKey.isError) && (
              <span className="text-xs text-destructive">
                {((saveHypixelKey.error ?? clearHypixelKey.error) as Error).message}
              </span>
            )}
          </div>

          <Separator />

          <div className="flex flex-col gap-2">
            <div className="flex items-center justify-between">
              <Label htmlFor="coflnet-token">Coflnet token (optional)</Label>
              {status.data?.coflnet_token_set && <Badge variant="secondary">configured</Badge>}
            </div>
            <div className="flex gap-2">
              <Input
                id="coflnet-token"
                type="password"
                placeholder={
                  status.data?.coflnet_token_set ? "••••••••••••" : "Paste your token"
                }
                value={coflnetToken}
                onChange={(e) => setCoflnetToken(e.target.value)}
              />
              <Button
                size="sm"
                disabled={!coflnetToken || saveCoflnetToken.isPending}
                onClick={() => saveCoflnetToken.mutate()}
              >
                {saveCoflnetToken.isPending ? "Saving..." : "Save"}
              </Button>
              {status.data?.coflnet_token_set && (
                <Button
                  size="sm"
                  variant="outline"
                  disabled={clearCoflnetToken.isPending}
                  onClick={() => clearCoflnetToken.mutate()}
                >
                  Clear
                </Button>
              )}
            </div>
            {(saveCoflnetToken.isError || clearCoflnetToken.isError) && (
              <span className="text-xs text-destructive">
                {((saveCoflnetToken.error ?? clearCoflnetToken.error) as Error).message}
              </span>
            )}
          </div>

          <Separator />

          <div className="flex flex-col gap-2">
            <div className="flex items-center justify-between">
              <Label htmlFor="default-ign">Default IGN</Label>
              {status.data?.default_ign && <Badge variant="secondary">configured</Badge>}
            </div>
            <div className="flex gap-2">
              <Input
                id="default-ign"
                placeholder="Your Minecraft IGN"
                value={defaultIgn}
                onChange={(e) => {
                  setDefaultIgn(e.target.value);
                  saveDefaultIgn.reset();
                }}
              />
              <Button
                size="sm"
                disabled={saveDefaultIgn.isPending}
                onClick={() => saveDefaultIgn.mutate()}
              >
                {saveDefaultIgn.isPending ? "Saving..." : "Save"}
              </Button>
            </div>
            {saveDefaultIgn.isError && (
              <span className="text-xs text-destructive">
                {(saveDefaultIgn.error as Error).message}
              </span>
            )}
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
