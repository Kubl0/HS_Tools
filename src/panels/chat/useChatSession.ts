// Chat drawer state (docs/SPEC.md §6, §8 M5 5c) -- wires the already-built
// engine (`chatLoop.runChatTurn`) and persistence (`services::chat`) into
// something a React panel can render. Owns: the conversation list, the
// active conversation's turn history (both loaded-from-SQLite and freshly
// produced live), and one send-in-flight state machine.
//
// Rendering model: a conversation is a sequence of "cycles," one per user
// message -- a user bubble, zero or more tool-call chips, and a closing
// assistant bubble. `chatLoop.runChatTurn` itself never synthesizes that
// closing bubble (see its own module comment); this hook does, immediately
// after each call, and that synthesized `ChatTurn::Assistant{tool_calls:[]}`
// is what gets persisted -- `text: null` when `finalText` came back empty,
// for *any* reason (provider hiccup or otherwise), which is exactly the
// "one ordinary fallback case" decided in docs/SPEC.md §8 M5 5a's notes:
// this hook does not branch on *why* text is missing, only on whether it is.

import { useCallback, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "@/services/api";
import { createProvider } from "@/ai/client";
import { runChatTurn } from "@/ai/chatLoop";
import type { ExecutedToolCall } from "@/ai/chatLoop";
import { buildSystemPrompt } from "@/ai/systemPrompt";
import type { NumberFlag } from "@/ai/numericValidator";
import type { AiToolDef, ChatTurn, PersistedChatTurn, ProviderKind } from "@/services/bindings";
import { buildProfileContextText } from "./profileContext";

export interface ChipState {
  id: string;
  name: string;
  argumentsJson: string;
  resultJson?: string;
  isError?: boolean;
  done: boolean;
}

export interface CycleView {
  id: string;
  userText: string;
  chips: ChipState[];
  /** Real prose, or `null` while streaming/pending and while `isFallback` is true. */
  assistantText: string | null;
  /** True whenever this cycle ended with no real answer text, for any reason -- see module header. */
  isFallback: boolean;
  hitRoundCap: boolean;
  numberFlags: NumberFlag[];
  providerError?: string;
  streaming: boolean;
  /** Exact `ChatTurn`s this cycle contributes to conversation history for the *next* send -- empty until the cycle finishes (or reloaded from persistence). */
  rawTurns: ChatTurn[];
}

const CONVERSATIONS_KEY = ["chat-conversations"];

function newChip(call: { id: string; name: string; arguments_json: string }): ChipState {
  return { id: call.id, name: call.name, argumentsJson: call.arguments_json, done: false };
}

/** Reconstructs render-ready cycles from a loaded conversation's persisted turns (see module header for the shape). */
function groupPersistedTurns(persisted: PersistedChatTurn[]): CycleView[] {
  const cycles: CycleView[] = [];
  let userText: string | null = null;
  let rawTurns: ChatTurn[] = [];
  let chips: ChipState[] = [];

  const flush = (final: PersistedChatTurn | null) => {
    if (userText === null) return;
    let assistantText: string | null = null;
    let isFallback = false;
    let hitRoundCap = false;
    let numberFlags: NumberFlag[] = [];
    if (final && final.turn.kind === "assistant") {
      const text = final.turn.text;
      if (text && text.trim() !== "") {
        assistantText = text;
      } else {
        isFallback = true;
      }
      hitRoundCap = final.hit_round_cap;
      if (final.number_flags_json) {
        try {
          numberFlags = JSON.parse(final.number_flags_json) as NumberFlag[];
        } catch {
          numberFlags = [];
        }
      }
    } else {
      isFallback = true;
    }
    cycles.push({
      id: crypto.randomUUID(),
      userText,
      chips,
      assistantText,
      isFallback,
      hitRoundCap,
      numberFlags,
      streaming: false,
      rawTurns,
    });
    userText = null;
    rawTurns = [];
    chips = [];
  };

  for (const p of persisted) {
    if (p.turn.kind === "user") {
      flush(null);
      userText = p.turn.text;
      rawTurns = [p.turn];
      continue;
    }
    if (userText === null) continue; // defensive: stray turn before any user turn
    rawTurns.push(p.turn);
    if (p.turn.kind === "assistant" && p.turn.tool_calls && p.turn.tool_calls.length > 0) {
      for (const call of p.turn.tool_calls) chips.push(newChip(call));
    } else if (p.turn.kind === "tool_result") {
      const toolResult = p.turn;
      chips = chips.map((c) =>
        c.id === toolResult.tool_call_id
          ? { ...c, resultJson: toolResult.content, isError: toolResult.is_error, done: true }
          : c,
      );
    } else if (p.turn.kind === "assistant") {
      flush(p);
    }
  }
  flush(null);
  return cycles;
}

export function useChatSession() {
  const queryClient = useQueryClient();
  const [conversationId, setConversationId] = useState<number | null>(null);
  const [cycles, setCycles] = useState<CycleView[]>([]);
  const [sending, setSending] = useState(false);
  const [blockedReason, setBlockedReason] = useState<string | null>(null);
  const [attachProfile, setAttachProfile] = useState(false);
  const [loadingConversation, setLoadingConversation] = useState(false);
  const cyclesRef = useRef<CycleView[]>([]);
  cyclesRef.current = cycles;

  const settings = useQuery({ queryKey: ["settings-status"], queryFn: api.getSettingsStatus });
  const toolsQuery = useQuery({ queryKey: ["ai-tools"], queryFn: api.listAiTools, staleTime: Infinity });
  const conversations = useQuery({ queryKey: CONVERSATIONS_KEY, queryFn: api.listChatConversations });

  function updateLastCycle(updater: (c: CycleView) => CycleView) {
    setCycles((prev) => {
      if (prev.length === 0) return prev;
      const copy = prev.slice();
      copy[copy.length - 1] = updater(copy[copy.length - 1]);
      return copy;
    });
  }

  const selectConversation = useCallback(async (id: number) => {
    setLoadingConversation(true);
    try {
      const detail = await api.getChatConversation(id);
      setConversationId(id);
      setCycles(detail ? groupPersistedTurns(detail.turns) : []);
    } finally {
      setLoadingConversation(false);
    }
  }, []);

  const newConversation = useCallback(() => {
    setConversationId(null);
    setCycles([]);
    setBlockedReason(null);
  }, []);

  const deleteConversation = useCallback(
    async (id: number) => {
      await api.deleteChatConversation(id);
      if (conversationId === id) newConversation();
      queryClient.invalidateQueries({ queryKey: CONVERSATIONS_KEY });
    },
    [conversationId, newConversation, queryClient],
  );

  const sendMessage = useCallback(
    async (rawText: string) => {
      const text = rawText.trim();
      if (!text || sending || !settings.data) return;
      setBlockedReason(null);

      // Mandatory before every send, not just once at startup (docs/SPEC.md
      // §6): Ollama can be stopped or the model swapped out from under the
      // app at any time.
      if (settings.data.ai_provider === "ollama") {
        const status = await api.getOllamaStatus(settings.data.ai_base_url, settings.data.ai_model);
        if (!status.running) {
          setBlockedReason(`Ollama isn't reachable at ${settings.data.ai_base_url}.`);
          return;
        }
        if (status.model_supports_tools !== true) {
          setBlockedReason(
            settings.data.ai_model
              ? `"${settings.data.ai_model}" doesn't support tool calling -- pick a different model in Settings.`
              : "No model selected -- pick one that supports tool calling in Settings.",
          );
          return;
        }
      }

      setSending(true);

      let convId = conversationId;
      if (convId === null) {
        convId = await api.createChatConversation(
          text.length > 80 ? `${text.slice(0, 77)}...` : text,
          settings.data.ai_provider,
          settings.data.ai_model,
        );
        setConversationId(convId);
      }

      let profileContextText: string | undefined;
      if (attachProfile) {
        if (!settings.data.default_ign) {
          setBlockedReason('"Attach my profile" is on, but no default IGN is set in Settings.');
          setSending(false);
          return;
        }
        try {
          const profile = await api.getProfile(settings.data.default_ign, null);
          if (profile) profileContextText = buildProfileContextText(profile);
        } catch {
          // A failed profile fetch just means this send goes out without
          // the attachment -- the toggle staying on isn't worth blocking
          // the whole message over.
        }
      }

      const systemTurns: ChatTurn[] = [{ kind: "system", text: buildSystemPrompt() }];
      if (profileContextText) systemTurns.push({ kind: "system", text: profileContextText });
      const historyTurns: ChatTurn[] = cyclesRef.current.flatMap((c) => c.rawTurns);
      const userTurn: ChatTurn = { kind: "user", text };

      const newCycle: CycleView = {
        id: crypto.randomUUID(),
        userText: text,
        chips: [],
        assistantText: null,
        isFallback: false,
        hitRoundCap: false,
        numberFlags: [],
        streaming: true,
        rawTurns: [],
      };
      setCycles((prev) => [...prev, newCycle]);

      const provider = createProvider(settings.data.ai_provider as ProviderKind);
      const tools: AiToolDef[] = toolsQuery.data ?? [];
      let liveText = "";

      const result = await runChatTurn({
        provider,
        turns: [...systemTurns, ...historyTurns, userTurn],
        tools,
        config: { baseUrl: settings.data.ai_base_url, model: settings.data.ai_model },
        currentUserText: text,
        profileContextText,
        liveHandlers: {
          onRoundStart: () => {
            liveText = "";
            updateLastCycle((c) => ({ ...c, assistantText: null }));
          },
          onTextDelta: (delta) => {
            liveText += delta;
            const snapshot = liveText;
            updateLastCycle((c) => ({ ...c, assistantText: snapshot }));
          },
          onToolCallStart: (call) => {
            updateLastCycle((c) => ({ ...c, chips: [...c.chips, newChip(call)] }));
          },
          onToolCallDone: (executed: ExecutedToolCall) => {
            updateLastCycle((c) => ({
              ...c,
              chips: c.chips.map((chip) =>
                chip.id === executed.id
                  ? { ...chip, resultJson: executed.resultJson, isError: executed.isError, done: true }
                  : chip,
              ),
            }));
          },
        },
      });

      const isEmpty = !result.providerError && result.finalText.trim() === "";
      const finalAssistantTurn: ChatTurn = {
        kind: "assistant",
        text: result.providerError || isEmpty ? null : result.finalText,
        tool_calls: [],
      };
      const newTurnsSinceUser = result.turns.slice(systemTurns.length + historyTurns.length + 1);
      const turnsToPersist: ChatTurn[] = result.providerError
        ? [userTurn]
        : [userTurn, ...newTurnsSinceUser, finalAssistantTurn];
      const hitRoundCap = !result.providerError && result.hitRoundCap;
      const numberFlagsJson =
        !result.providerError && !isEmpty && result.numberFlags.length > 0
          ? JSON.stringify(result.numberFlags)
          : null;

      updateLastCycle((c) => ({
        ...c,
        assistantText: result.providerError || isEmpty ? null : result.finalText,
        isFallback: !result.providerError && isEmpty,
        providerError: result.providerError,
        hitRoundCap,
        numberFlags: result.providerError || isEmpty ? [] : result.numberFlags,
        streaming: false,
        rawTurns: turnsToPersist,
      }));

      try {
        await api.appendChatTurns(convId, turnsToPersist, hitRoundCap, numberFlagsJson);
        queryClient.invalidateQueries({ queryKey: CONVERSATIONS_KEY });
      } catch (e) {
        tracingWarn(e);
      }
      setSending(false);
    },
    [attachProfile, conversationId, queryClient, sending, settings.data, toolsQuery.data],
  );

  function tracingWarn(e: unknown) {
    // eslint-disable-next-line no-console
    console.warn("failed to persist chat turns", e);
  }

  const ollamaModelChosen = useMemo(
    () => Boolean(settings.data?.ai_model),
    [settings.data?.ai_model],
  );

  return {
    conversations,
    conversationId,
    cycles,
    sending,
    blockedReason,
    attachProfile,
    setAttachProfile,
    loadingConversation,
    settingsData: settings.data,
    settingsReady: settings.isSuccess,
    ollamaModelChosen,
    selectConversation,
    newConversation,
    deleteConversation,
    sendMessage,
  };
}
