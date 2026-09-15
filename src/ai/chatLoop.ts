// Multi-round tool-use loop (docs/SPEC.md §6, §8 M5).
//
// `stream_ai_chat` performs exactly one provider round trip and returns --
// it has no loop or cap of its own (see `ai::provider`'s own doc comment on
// the Rust side). This module is "whatever calls streamChat" that §6 says
// owns the loop: call -> execute any requested tools -> append results ->
// repeat, capped at 8 tool-executing rounds, until the model produces a
// text-only response. A tool execution failure becomes a `ChatTurn::ToolResult`
// with `is_error: true` fed back to the model, never an exception that
// aborts the conversation -- the try/catch around every dispatch entry below
// is what makes that true even for tools this module doesn't know about or
// that throw instead of returning a typed error.
//
// The cap never ends a turn on a raw tool result. If round 8 still comes
// back wanting more tools, `runClosingRound` issues one guaranteed extra
// round with `tools: []` -- the wire format then omits `tools` entirely, so
// neither provider API can return a tool call at all, and the model must
// answer from what it already has. So a turn is always either (a) a normal
// round that came back with no tool calls, or (b) 8 tool-executing rounds
// plus that forced closing round -- never a turn that ends mid-tool-call
// with no prose. `hitRoundCap` on the result marks case (b) for the UI so
// it can note "answered under the tool-round limit"; `finalText` can in
// principle still be empty if the model produces nothing even when forced,
// but that's a model-behavior edge case, not the loop's normal shape.
//
// Once the loop ends in a real text answer, this also runs the numeric
// validator (numericValidator.ts) over that answer, using this turn's
// successful tool results + the user's own message text + (if attached,
// once the 5c "attach profile" toggle exists) profile context as the
// allowed sources -- same design note as `numericValidator.ts`: this
// produces structured flags for a future UI to render as a badge, it does
// not render anything itself and never blocks the answer.

import { commands, type AiToolDef, type ChatTurn, type ToolCall } from "@/services/bindings";
import type { ChatProvider, ProviderRequestConfig } from "@/ai/client";
import { findUngroundedNumbers, type NumberFlag } from "@/ai/numericValidator";

export const MAX_TOOL_ROUNDS = 8;

export interface ExecutedToolCall {
  id: string;
  name: string;
  argumentsJson: string;
  resultJson: string;
  isError: boolean;
}

/**
 * Optional live-progress hooks for a UI that wants to render a turn as it
 * happens (5c's chat panel) rather than only seeing the aggregated result
 * once the whole turn finishes. Purely additive -- `runChatTurn`'s return
 * value and behavior are identical whether or not these are passed; they
 * exist because the panel needs streaming text and tool-call chips to
 * appear live, which the aggregate result alone can't provide.
 */
export interface RunChatTurnLiveHandlers {
  /** Fired once per round, before that round's own stream starts -- lets the caller reset any per-round "live text so far" buffer it's showing (e.g. a round that only narrated before calling a tool shouldn't leave that text stuck on screen once the real answer starts streaming in a later round). */
  onRoundStart?: (round: number) => void;
  /** Raw text deltas for whichever round is currently streaming. */
  onTextDelta?: (text: string) => void;
  /** Fired the moment a tool call is ready, before it executes -- lets the panel show a chip in a "running" state immediately. */
  onToolCallStart?: (call: ToolCall) => void;
  /** Fired once that same call has executed -- the panel updates its chip with the real result. */
  onToolCallDone?: (call: ExecutedToolCall) => void;
}

export interface RunChatTurnInput {
  provider: ChatProvider;
  /** Full turn history up to and including the newest `User` turn (the system prompt should already be the first entry). */
  turns: ChatTurn[];
  tools: AiToolDef[];
  config: ProviderRequestConfig;
  /** This turn's literal user message text -- validator source (b). Passed explicitly rather than re-derived from `turns` so there's no ambiguity about which `User` turn is "current" in a multi-turn history. */
  currentUserText: string;
  /** Attached-profile text/JSON, when the "attach profile" toggle (5c) is on -- validator source (c). */
  profileContextText?: string;
  maxRounds?: number;
  /** Live-progress hooks for a streaming UI (5c) -- see `RunChatTurnLiveHandlers`. */
  liveHandlers?: RunChatTurnLiveHandlers;
}

export interface RunChatTurnResult {
  /** `input.turns` plus every `Assistant`/`ToolResult` turn this call produced. */
  turns: ChatTurn[];
  finalText: string;
  toolCallsThisTurn: ExecutedToolCall[];
  numberFlags: NumberFlag[];
  stopReason: string;
  /** Provider round trips actually used -- up to `maxRounds + 1` when a closing round (see module header comment) was forced. */
  roundsUsed: number;
  /** True when the tool-round cap forced a closing round with `tools: []`. `finalText` is still real prose in the normal case -- this is informational for the UI, not a sign the answer is truncated. */
  hitRoundCap: boolean;
  /** Set when the provider itself errored (network/API failure) -- distinct from a tool error, which never reaches here. */
  providerError?: string;
}

type ToolExecResult = { ok: true; data: unknown } | { ok: false; error: string };

async function fromTypedResult<T>(p: Promise<{ status: "ok"; data: T } | { status: "error"; error: string }>): Promise<ToolExecResult> {
  try {
    const r = await p;
    return r.status === "ok" ? { ok: true, data: r.data } : { ok: false, error: r.error };
  } catch (e) {
    return { ok: false, error: e instanceof Error ? e.message : String(e) };
  }
}

async function fromInfallible<T>(p: Promise<T>): Promise<ToolExecResult> {
  try {
    return { ok: true, data: await p };
  } catch (e) {
    return { ok: false, error: e instanceof Error ? e.message : String(e) };
  }
}

/**
 * One entry per tool `ai::tools::list_ai_tools` (Rust) advertises. A tool's
 * name is literally the real `#[tauri::command]`'s name (see that module's
 * doc comment), so this just extracts the model's named JSON args in the
 * right order and calls straight through -- no separate execution registry
 * on the Rust side, same precedent this codebase already established.
 */
const TOOL_DISPATCH: Record<string, (args: Record<string, unknown>) => Promise<ToolExecResult>> = {
  get_bazaar_product: (a) => fromTypedResult(commands.getBazaarProduct(a.productId as string)),
  search_bazaar: (a) => fromTypedResult(commands.searchBazaar(a.query as string, a.limit as number)),
  get_bazaar_history: (a) =>
    fromTypedResult(commands.getBazaarHistory(a.productId as string, a.interval as string, (a.from as number) ?? null, (a.to as number) ?? null)),
  get_bazaar_spreads: (a) => fromTypedResult(commands.getBazaarSpreads((a.minVolume as number) ?? null, a.limit as number)),

  get_lowest_bin: (a) => fromTypedResult(commands.getLowestBin(a.itemId as string)),
  get_sale_history: (a) => fromTypedResult(commands.getSaleHistory(a.itemId as string, a.days as number)),
  get_auction_stats: (a) => fromTypedResult(commands.getAuctionStats(a.itemId as string, a.days as number)),
  search_active_bins: (a) => fromTypedResult(commands.searchActiveBins(a.query as string, a.limit as number)),

  search_recipe_items: (a) => fromTypedResult(commands.searchRecipeItems(a.query as string, a.limit as number)),
  get_recipe_tree: (a) => fromTypedResult(commands.getRecipeTree(a.itemId as string, a.depth as number)),
  get_recipe_uses: (a) => fromTypedResult(commands.getRecipeUses(a.itemId as string)),

  list_forge_recipes: () => fromTypedResult(commands.listForgeRecipes()),
  get_forge_profit: (a) => fromTypedResult(commands.getForgeProfit(a.recipeId as string, a.quickForgeLevel as number)),
  rank_forge_profits: (a) => fromTypedResult(commands.rankForgeProfits(a.quickForgeLevel as number, (a.minMargin as number) ?? null)),

  get_skyblock_time: () => fromInfallible(commands.getSkyblockTime()),
  list_upcoming_events: (a) => fromTypedResult(commands.listUpcomingEvents(a.withinHours as number)),
  list_timers: () => fromTypedResult(commands.listTimers()),
  create_timer: (a) =>
    fromTypedResult(
      commands.createTimer(
        a.label as string,
        (a.durationSecs as number) ?? null,
        (a.targetAt as number) ?? null,
        (a.repeatSecs as number) ?? null,
        a.notify as boolean,
      ),
    ),
  cancel_timer: (a) => fromTypedResult(commands.cancelTimer(a.id as number)),

  list_external_tools: () => fromInfallible(commands.listExternalTools()),

  value_item_by_id: (a) => fromTypedResult(commands.valueItemById(a.itemId as string)),
  value_item_bytes: (a) => fromTypedResult(commands.valueItemBytes(a.itemBytes as string)),
  value_active_bin: (a) => fromTypedResult(commands.valueActiveBin(a.listing as Parameters<typeof commands.valueActiveBin>[0])),
  compare_upgrade: (a) =>
    fromTypedResult(
      commands.compareUpgrade(
        a.from as Parameters<typeof commands.compareUpgrade>[0],
        a.to as Parameters<typeof commands.compareUpgrade>[1],
      ),
    ),

  list_profiles: (a) => fromTypedResult(commands.listProfiles(a.ign as string)),
  get_profile: (a) => fromTypedResult(commands.getProfile(a.ign as string, (a.profileName as string) ?? null)),
  get_inventory_value: (a) => fromTypedResult(commands.getInventoryValue(a.ign as string, (a.profileName as string) ?? null)),

  search_wiki: (a) => fromTypedResult(commands.searchWiki(a.query as string, a.limit as number)),
  get_wiki_article: (a) => fromTypedResult(commands.getWikiArticle(a.source as string, a.title as string)),
};

async function executeTool(call: ToolCall): Promise<ExecutedToolCall> {
  const dispatch = TOOL_DISPATCH[call.name];
  if (!dispatch) {
    return {
      id: call.id,
      name: call.name,
      argumentsJson: call.arguments_json,
      resultJson: JSON.stringify({ error: `unknown tool "${call.name}"` }),
      isError: true,
    };
  }

  let args: Record<string, unknown>;
  try {
    args = JSON.parse(call.arguments_json);
  } catch {
    return {
      id: call.id,
      name: call.name,
      argumentsJson: call.arguments_json,
      resultJson: JSON.stringify({ error: "model produced invalid JSON arguments for this tool call" }),
      isError: true,
    };
  }

  // Every dispatch entry is wrapped in fromTypedResult/fromInfallible, both
  // of which already catch -- this outer try/catch is the backstop for any
  // future dispatch entry that doesn't go through either helper.
  try {
    const result = await dispatch(args);
    return {
      id: call.id,
      name: call.name,
      argumentsJson: call.arguments_json,
      resultJson: result.ok ? JSON.stringify(result.data) : JSON.stringify({ error: result.error }),
      isError: !result.ok,
    };
  } catch (e) {
    return {
      id: call.id,
      name: call.name,
      argumentsJson: call.arguments_json,
      resultJson: JSON.stringify({ error: e instanceof Error ? e.message : String(e) }),
      isError: true,
    };
  }
}

export async function runChatTurn(input: RunChatTurnInput): Promise<RunChatTurnResult> {
  const maxRounds = input.maxRounds ?? MAX_TOOL_ROUNDS;
  const turns = [...input.turns];
  const toolCallsThisTurn: ExecutedToolCall[] = [];
  let stopReason = "end_turn";
  let providerError: string | undefined;
  let round = 0;

  for (round = 1; round <= maxRounds; round++) {
    input.liveHandlers?.onRoundStart?.(round);
    let textBuffer = "";
    const roundToolCalls: ToolCall[] = [];
    let roundError: string | undefined;

    await input.provider.streamChat(turns, input.tools, input.config, {
      onTextDelta: (text) => {
        textBuffer += text;
        input.liveHandlers?.onTextDelta?.(text);
      },
      onToolCall: (call) => {
        const toolCall: ToolCall = { id: call.id, name: call.name, arguments_json: call.argumentsJson };
        roundToolCalls.push(toolCall);
        input.liveHandlers?.onToolCallStart?.(toolCall);
      },
      onDone: (reason) => {
        stopReason = reason;
      },
      onError: (message) => {
        roundError = message;
      },
    });

    if (roundError) {
      providerError = roundError;
      return finalize(turns, "", toolCallsThisTurn, stopReason, round, false, providerError, input);
    }

    if (roundToolCalls.length === 0) {
      // Text-only response -- the turn is done.
      return finalize(turns, textBuffer, toolCallsThisTurn, stopReason, round, false, undefined, input);
    }

    turns.push({ kind: "assistant", text: textBuffer.length > 0 ? textBuffer : null, tool_calls: roundToolCalls });

    for (const call of roundToolCalls) {
      const executed = await executeTool(call);
      toolCallsThisTurn.push(executed);
      input.liveHandlers?.onToolCallDone?.(executed);
      turns.push({ kind: "tool_result", tool_call_id: executed.id, name: executed.name, content: executed.resultJson, is_error: executed.isError });
    }

    if (round === maxRounds) {
      // Cap reached and the model still wanted another tool round. Rather
      // than cut the turn off with raw tool results and no prose (which
      // would push "render a turn that ends in a tool result, not text"
      // onto every future UI), force one guaranteed closing round with
      // `tools: []`. An empty tools list means the wire format omits the
      // `tools` field entirely (`ai::provider`'s `build_openai_tools`/
      // `build_anthropic_tools` only add it when non-empty), which is a
      // structural guarantee, not a prompted one -- neither API shape can
      // return a tool call when it wasn't offered any tools, so the model
      // is forced to answer from what it already has. `finalText` can
      // still legitimately come back empty if the model produces nothing
      // even under that constraint; `hitRoundCap` stays the signal for the
      // UI to show "answered under the tool-round limit", separately from
      // whether text ended up empty.
      return await runClosingRound(turns, toolCallsThisTurn, input, round);
    }
  }

  // Unreachable (the loop always returns by `round === maxRounds`), kept
  // only so the function has a well-typed fallthrough.
  return finalize(turns, "", toolCallsThisTurn, "round_cap", round, true, undefined, input);
}

async function runClosingRound(
  turns: ChatTurn[],
  toolCallsThisTurn: ExecutedToolCall[],
  input: RunChatTurnInput,
  roundsBeforeClosing: number,
): Promise<RunChatTurnResult> {
  input.liveHandlers?.onRoundStart?.(roundsBeforeClosing + 1);
  let textBuffer = "";
  let stopReason = "end_turn";
  let roundError: string | undefined;

  await input.provider.streamChat(turns, [], input.config, {
    onTextDelta: (text) => {
      textBuffer += text;
      input.liveHandlers?.onTextDelta?.(text);
    },
    // No tools were offered this round, so the API cannot return a tool
    // call -- nothing to execute here even if a handler fired.
    onDone: (reason) => {
      stopReason = reason;
    },
    onError: (message) => {
      roundError = message;
    },
  });

  if (roundError) {
    return finalize(turns, "", toolCallsThisTurn, stopReason, roundsBeforeClosing + 1, true, roundError, input);
  }
  return finalize(turns, textBuffer, toolCallsThisTurn, stopReason, roundsBeforeClosing + 1, true, undefined, input);
}

function finalize(
  turns: ChatTurn[],
  finalText: string,
  toolCallsThisTurn: ExecutedToolCall[],
  stopReason: string,
  roundsUsed: number,
  hitRoundCap: boolean,
  providerError: string | undefined,
  input: RunChatTurnInput,
): RunChatTurnResult {
  const numberFlags =
    !providerError && finalText.length > 0
      ? findUngroundedNumbers(finalText, {
          toolResultsJson: toolCallsThisTurn.filter((c) => !c.isError).map((c) => c.resultJson),
          userMessageText: input.currentUserText,
          profileContextText: input.profileContextText,
        })
      : [];

  return { turns, finalText, toolCallsThisTurn, numberFlags, stopReason, roundsUsed, hitRoundCap, providerError };
}
