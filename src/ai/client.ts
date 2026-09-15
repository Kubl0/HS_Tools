// AI chat provider clients (docs/SPEC.md §6, §10 "AI provider default").
//
// Every provider streams through the same Rust command (`stream_ai_chat`) --
// the actual HTTP request and SSE parsing happen in Rust, never in this
// webview (CLAUDE.md rule 2, and the existing "secrets are write-only, never
// read back to the frontend" precedent `settings.rs` already uses for the
// Hypixel/Coflnet keys). These classes only shape the request, invoke that
// command, and listen for the `aiStreamEvent` events Rust emits while it
// streams -- there is no separate wire-format logic here per provider; that
// lives in `ai::provider` on the Rust side, keyed off `ChatConfig.provider`.
//
// Tool *execution* is not this module's job either: the chat loop (owned by
// whatever calls `streamChat`, e.g. the chat panel) invokes the same
// `commands.*` functions this app's other panels already call, by name --
// see `ai::tools`'s doc comment on the Rust side for why a tool's name is
// literally its command name.

import { commands, events, type AiToolDef, type ChatConfig, type ChatTurn, type OllamaStatus, type ProviderKind } from "@/services/bindings";

export interface ToolCallReady {
  id: string;
  name: string;
  /** JSON-encoded object -- `JSON.parse` it before invoking the matching command. */
  argumentsJson: string;
}

export interface ChatStreamHandlers {
  onTextDelta?: (text: string) => void;
  onToolCall?: (call: ToolCallReady) => void;
  onDone?: (stopReason: string) => void;
  onError?: (message: string) => void;
}

export interface ProviderRequestConfig {
  /** Falls back to the provider's own `defaultBaseUrl` when omitted. */
  baseUrl?: string;
  model: string;
  /** `undefined`/`<= 0` means "use the provider's own default". */
  maxTokens?: number;
}

export interface ChatProvider {
  readonly kind: ProviderKind;
  /** Shown in settings so the UI knows whether to render a key field. Ollama ignores any key sent regardless. */
  readonly requiresApiKey: boolean;
  readonly defaultBaseUrl: string | undefined;
  /**
   * Streams one provider turn. Resolves once the turn is fully done (a
   * `Done` or `Error` event has fired) -- callers drive their own
   * multi-round tool-use loop by calling this again with an updated `turns`
   * array after executing any tool calls `onToolCall` reported.
   */
  streamChat(turns: ChatTurn[], tools: AiToolDef[], config: ProviderRequestConfig, handlers: ChatStreamHandlers): Promise<void>;
}

abstract class BaseChatProvider implements ChatProvider {
  abstract readonly kind: ProviderKind;
  abstract readonly requiresApiKey: boolean;
  abstract readonly defaultBaseUrl: string | undefined;

  async streamChat(
    turns: ChatTurn[],
    tools: AiToolDef[],
    config: ProviderRequestConfig,
    handlers: ChatStreamHandlers,
  ): Promise<void> {
    const requestId = crypto.randomUUID();
    const chatConfig: ChatConfig = {
      provider: this.kind,
      base_url: config.baseUrl ?? this.defaultBaseUrl ?? "",
      model: config.model,
      max_tokens: config.maxTokens ?? 0,
    };

    const unlisten = await events.aiStreamEvent.listen(({ payload }) => {
      if (payload.request_id !== requestId) return;
      const kind = payload.kind;
      switch (kind.type) {
        case "text_delta":
          handlers.onTextDelta?.(kind.text);
          break;
        case "tool_call_ready":
          handlers.onToolCall?.({ id: kind.id, name: kind.name, argumentsJson: kind.arguments_json });
          break;
        case "done":
          handlers.onDone?.(kind.stop_reason);
          break;
        case "error":
          handlers.onError?.(kind.message);
          break;
      }
    });

    try {
      const result = await commands.streamAiChat(requestId, chatConfig, turns, tools);
      if (result.status === "error") {
        handlers.onError?.(result.error);
      }
    } finally {
      void unlisten();
    }
  }
}

/**
 * Default provider (§10): local, zero cost, no external network dependency
 * for the chat feature itself -- Ollama's own OpenAI-compatible endpoint.
 * Needs no API key; Rust sends a placeholder value Ollama ignores.
 */
export class OllamaProvider extends BaseChatProvider {
  readonly kind: ProviderKind = "ollama";
  readonly requiresApiKey = false;
  readonly defaultBaseUrl = "http://localhost:11434";

  /**
   * Checked live before every chat send that changes provider/model/base
   * URL, not just once at startup -- Ollama can be stopped or the model
   * swapped out from under the app at any time. Surface `!running` and
   * `model_supports_tools === false` as an explicit blocked state in the UI
   * (CLAUDE.md rule 5's "don't improvise" bar: a model without tool support
   * will never emit a real tool call, only prose that reads like an answer
   * but was never checked against real data) -- never let a chat send go
   * out silently against a model that can't use tools.
   */
  async checkStatus(baseUrl: string, model: string): Promise<OllamaStatus> {
    return commands.getOllamaStatus(baseUrl, model);
  }
}

/**
 * Bridge option for a machine without a capable local GPU (§10) -- same
 * OpenAI-compatible wire format as Ollama, but a configurable base URL and a
 * required API key (e.g. OpenRouter, or any other OpenAI-compatible host).
 */
export class OpenAiCompatProvider extends BaseChatProvider {
  readonly kind: ProviderKind = "open_ai_compat";
  readonly requiresApiKey = true;
  readonly defaultBaseUrl = undefined;
}

/**
 * Premium opt-in (§10) -- native Anthropic Messages API. `base_url` is
 * ignored server-side (Rust always targets api.anthropic.com for this
 * provider); kept in `ChatConfig` only for shape uniformity with the other
 * two providers.
 */
export class AnthropicProvider extends BaseChatProvider {
  readonly kind: ProviderKind = "anthropic";
  readonly requiresApiKey = true;
  readonly defaultBaseUrl = undefined;
}

export function createProvider(kind: ProviderKind): ChatProvider {
  switch (kind) {
    case "ollama":
      return new OllamaProvider();
    case "open_ai_compat":
      return new OpenAiCompatProvider();
    case "anthropic":
      return new AnthropicProvider();
  }
}

/** Fetched once per chat session and sent straight through as `tools` -- never hand-built (see this file's own header comment). */
export async function listAiTools(): Promise<AiToolDef[]> {
  return commands.listAiTools();
}
