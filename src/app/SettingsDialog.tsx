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
import type { ProviderKind } from "@/services/bindings";

const PROVIDER_OPTIONS: { value: ProviderKind; label: string; requiresApiKey: boolean }[] = [
  { value: "ollama", label: "Ollama (local, default)", requiresApiKey: false },
  { value: "open_ai_compat", label: "OpenAI-compatible (e.g. OpenRouter)", requiresApiKey: true },
  { value: "anthropic", label: "Anthropic (native, premium)", requiresApiKey: true },
];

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
  const [quickForgeLevel, setQuickForgeLevel] = useState("");
  const [aiProvider, setAiProvider] = useState<ProviderKind>("ollama");
  const [aiBaseUrl, setAiBaseUrl] = useState("");
  const [aiModel, setAiModel] = useState("");
  const [aiApiKey, setAiApiKeyInput] = useState("");
  const [ollamaChecked, setOllamaChecked] = useState(false);

  useEffect(() => {
    if (status.data) {
      setDefaultIgn(status.data.default_ign ?? "");
      setQuickForgeLevel(status.data.quick_forge_level ? String(status.data.quick_forge_level) : "");
      setAiProvider(status.data.ai_provider as ProviderKind);
      setAiBaseUrl(status.data.ai_base_url);
      setAiModel(status.data.ai_model);
    }
  }, [status.data]);

  const ollamaStatus = useQuery({
    queryKey: ["ollama-status", aiBaseUrl, aiModel],
    queryFn: () => api.getOllamaStatus(aiBaseUrl, aiModel),
    enabled: false,
  });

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

  const saveQuickForgeLevel = useMutation({
    mutationFn: () => api.setQuickForgeLevel(Number(quickForgeLevel) || 0),
    onSuccess: invalidateStatus,
  });

  const saveAiProvider = useMutation({
    mutationFn: (provider: ProviderKind) => api.setAiProvider(provider),
    onSuccess: invalidateStatus,
  });

  const saveAiBaseUrl = useMutation({
    mutationFn: () => api.setAiBaseUrl(aiBaseUrl),
    onSuccess: invalidateStatus,
  });

  const saveAiModel = useMutation({
    mutationFn: () => api.setAiModel(aiModel),
    onSuccess: invalidateStatus,
  });

  const saveAiApiKey = useMutation({
    mutationFn: () => api.setAiApiKey(aiApiKey),
    onSuccess: () => {
      setAiApiKeyInput("");
      invalidateStatus();
    },
  });

  const clearAiApiKey = useMutation({
    mutationFn: api.clearAiApiKey,
    onSuccess: invalidateStatus,
  });

  const selectedProviderMeta = PROVIDER_OPTIONS.find((p) => p.value === aiProvider);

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

          <Separator />

          <div className="flex flex-col gap-2">
            <Label htmlFor="quick-forge-level">Quick Forge perk level</Label>
            <p className="text-xs text-muted-foreground">
              Your Heart of the Mountain Quick Forge level (0 if you haven't taken the perk).
              Used to compute forge durations in the Forge panel.
            </p>
            <div className="flex gap-2">
              <Input
                id="quick-forge-level"
                type="number"
                min={0}
                max={21}
                placeholder="0"
                value={quickForgeLevel}
                onChange={(e) => {
                  setQuickForgeLevel(e.target.value);
                  saveQuickForgeLevel.reset();
                }}
              />
              <Button
                size="sm"
                disabled={saveQuickForgeLevel.isPending}
                onClick={() => saveQuickForgeLevel.mutate()}
              >
                {saveQuickForgeLevel.isPending ? "Saving..." : "Save"}
              </Button>
            </div>
            {saveQuickForgeLevel.isError && (
              <span className="text-xs text-destructive">
                {(saveQuickForgeLevel.error as Error).message}
              </span>
            )}
          </div>

          <Separator />

          <div className="flex flex-col gap-2">
            <Label htmlFor="ai-provider">AI chat provider</Label>
            <select
              id="ai-provider"
              value={aiProvider}
              onChange={(e) => {
                const provider = e.target.value as ProviderKind;
                setAiProvider(provider);
                setOllamaChecked(false);
                saveAiProvider.mutate(provider);
              }}
              className="h-9 rounded-md border border-input bg-transparent px-3 text-sm"
            >
              {PROVIDER_OPTIONS.map((p) => (
                <option key={p.value} value={p.value}>
                  {p.label}
                </option>
              ))}
            </select>

            {aiProvider === "ollama" && (
              <p className="text-xs text-muted-foreground">
                Local, zero cost, no external network dependency for chat itself. The model must
                support tool calling (check with <code>ollama show &lt;model&gt;</code>) --
                <code> qwen3-coder:30b</code> is the most reliable choice, <code>gpt-oss:20b</code>{" "}
                a lighter alternative.
              </p>
            )}

            <Label htmlFor="ai-base-url" className="mt-1">
              Base URL
            </Label>
            <div className="flex gap-2">
              <Input
                id="ai-base-url"
                placeholder="http://localhost:11434"
                value={aiBaseUrl}
                onChange={(e) => {
                  setAiBaseUrl(e.target.value);
                  setOllamaChecked(false);
                  saveAiBaseUrl.reset();
                }}
              />
              <Button size="sm" disabled={saveAiBaseUrl.isPending} onClick={() => saveAiBaseUrl.mutate()}>
                {saveAiBaseUrl.isPending ? "Saving..." : "Save"}
              </Button>
            </div>

            <Label htmlFor="ai-model" className="mt-1">
              Model
            </Label>
            <div className="flex gap-2">
              <Input
                id="ai-model"
                placeholder={aiProvider === "ollama" ? "qwen3-coder:30b" : "model name"}
                value={aiModel}
                onChange={(e) => {
                  setAiModel(e.target.value);
                  setOllamaChecked(false);
                  saveAiModel.reset();
                }}
              />
              <Button size="sm" disabled={saveAiModel.isPending} onClick={() => saveAiModel.mutate()}>
                {saveAiModel.isPending ? "Saving..." : "Save"}
              </Button>
            </div>

            {aiProvider === "ollama" && (
              <div className="flex flex-col gap-1">
                <Button
                  size="sm"
                  variant="outline"
                  disabled={!aiBaseUrl || !aiModel || ollamaStatus.isFetching}
                  onClick={() => {
                    setOllamaChecked(true);
                    void ollamaStatus.refetch();
                  }}
                >
                  {ollamaStatus.isFetching ? "Checking..." : "Check Ollama status"}
                </Button>
                {ollamaChecked && ollamaStatus.data && (
                  <p className="text-xs">
                    {!ollamaStatus.data.running ? (
                      <span className="text-destructive">
                        Not reachable at {aiBaseUrl}. Is Ollama running?
                      </span>
                    ) : ollamaStatus.data.model_supports_tools === true ? (
                      <span className="text-emerald-600 dark:text-emerald-400">
                        Running -- &quot;{aiModel}&quot; supports tool calling.
                      </span>
                    ) : ollamaStatus.data.model_supports_tools === false ? (
                      <span className="text-destructive">
                        Running, but &quot;{aiModel}&quot; doesn&apos;t support tool calling.
                      </span>
                    ) : (
                      <span className="text-destructive">
                        Running, but &quot;{aiModel}&quot; isn&apos;t installed. Installed:{" "}
                        {ollamaStatus.data.installed_models.join(", ") || "(none)"}
                      </span>
                    )}
                  </p>
                )}
              </div>
            )}

            {selectedProviderMeta?.requiresApiKey && (
              <>
                <div className="flex items-center justify-between">
                  <Label htmlFor="ai-api-key" className="mt-1">
                    API key
                  </Label>
                  {status.data?.ai_api_key_set && <Badge variant="secondary">configured</Badge>}
                </div>
                <div className="flex gap-2">
                  <Input
                    id="ai-api-key"
                    type="password"
                    placeholder={status.data?.ai_api_key_set ? "••••••••••••" : "Paste your API key"}
                    value={aiApiKey}
                    onChange={(e) => setAiApiKeyInput(e.target.value)}
                  />
                  <Button
                    size="sm"
                    disabled={!aiApiKey || saveAiApiKey.isPending}
                    onClick={() => saveAiApiKey.mutate()}
                  >
                    {saveAiApiKey.isPending ? "Saving..." : "Save"}
                  </Button>
                  {status.data?.ai_api_key_set && (
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={clearAiApiKey.isPending}
                      onClick={() => clearAiApiKey.mutate()}
                    >
                      Clear
                    </Button>
                  )}
                </div>
              </>
            )}
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
