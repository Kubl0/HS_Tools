import { useEffect, useRef, useState } from "react";
import {
  Bot,
  History,
  MessageSquare,
  Plus,
  Send,
  TriangleAlert,
  User,
  X,
} from "lucide-react";
import { cn } from "cn";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { useUiStore } from "@/store/uiStore";
import { useChatSession, type CycleView } from "./useChatSession";
import { ToolCallChip } from "./ToolCallChip";

function FallbackBubble({ hitRoundCap }: { hitRoundCap: boolean }) {
  return (
    <div className="flex flex-col gap-1">
      {hitRoundCap && (
        <Badge variant="outline" className="w-fit font-normal text-muted-foreground">
          Reached the tool-call limit -- answered with what was available
        </Badge>
      )}
      <div className="rounded-md border border-dashed border-border px-3 py-2 text-xs text-muted-foreground">
        Model nie zwrócił odpowiedzi -- spróbuj ponownie. (The model didn&apos;t return a
        response, try again.)
      </div>
    </div>
  );
}

function ErrorBubble({ message }: { message: string }) {
  return (
    <div className="flex items-start gap-1.5 rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
      <TriangleAlert className="mt-0.5 size-3.5 shrink-0" />
      <span>{message}</span>
    </div>
  );
}

function CycleBlock({ cycle }: { cycle: CycleView }) {
  return (
    <div className="flex flex-col gap-2">
      <div className="flex justify-end">
        <div className="max-w-[85%] rounded-md bg-primary/10 px-3 py-1.5 text-sm">
          {cycle.userText}
        </div>
      </div>

      {cycle.chips.length > 0 && (
        <div className="flex flex-col gap-1 pl-1">
          {cycle.chips.map((chip) => (
            <ToolCallChip key={chip.id} chip={chip} />
          ))}
        </div>
      )}

      {cycle.providerError ? (
        <ErrorBubble message={cycle.providerError} />
      ) : cycle.isFallback && !cycle.streaming ? (
        <FallbackBubble hitRoundCap={cycle.hitRoundCap} />
      ) : cycle.assistantText !== null ? (
        <div className="flex flex-col gap-1">
          {cycle.hitRoundCap && (
            <Badge variant="outline" className="w-fit font-normal text-muted-foreground">
              Reached the tool-call limit -- answered with what was available
            </Badge>
          )}
          <div className="flex items-start gap-1.5">
            <Bot className="mt-0.5 size-3.5 shrink-0 text-muted-foreground" />
            <div className="min-w-0 flex-1 whitespace-pre-wrap text-sm">
              {cycle.assistantText}
              {cycle.streaming && <span className="animate-pulse">▌</span>}
              {cycle.numberFlags.length > 0 && (
                <div className="mt-1 flex flex-wrap gap-1">
                  {cycle.numberFlags.map((f, i) => (
                    <Badge
                      key={i}
                      variant="outline"
                      className="border-amber-500/50 font-normal text-amber-600 dark:text-amber-400"
                      title={`"${f.raw}" doesn't match any number from this turn's tool results, your message, or attached profile context`}
                    >
                      ⚠ unverified: {f.raw}
                    </Badge>
                  ))}
                </div>
              )}
            </div>
          </div>
        </div>
      ) : cycle.streaming ? (
        <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
          <Bot className="size-3.5 shrink-0" />
          <span className="animate-pulse">thinking...</span>
        </div>
      ) : null}
    </div>
  );
}

function ConversationHistory({
  conversations,
  onSelect,
  onDelete,
}: {
  conversations: { id: number; title: string }[];
  onSelect: (id: number) => void;
  onDelete: (id: number) => void;
}) {
  if (conversations.length === 0) {
    return <div className="px-3 py-2 text-xs text-muted-foreground">No past conversations yet.</div>;
  }
  return (
    <ul className="max-h-56 overflow-y-auto border-b">
      {conversations.map((c) => (
        <li
          key={c.id}
          className="group flex items-center gap-2 border-b border-border/40 px-3 py-1.5 text-xs hover:bg-muted/40"
        >
          <button type="button" onClick={() => onSelect(c.id)} className="min-w-0 flex-1 truncate text-left">
            {c.title}
          </button>
          <button
            type="button"
            onClick={() => onDelete(c.id)}
            aria-label="Delete conversation"
            className="text-muted-foreground opacity-0 group-hover:opacity-100"
          >
            <X className="size-3" />
          </button>
        </li>
      ))}
    </ul>
  );
}

export function ChatDrawer() {
  const open = useUiStore((s) => s.chatDrawerOpen);
  const setOpen = useUiStore((s) => s.setChatDrawerOpen);
  const session = useChatSession();
  const [input, setInput] = useState("");
  const [showHistory, setShowHistory] = useState(false);
  const scrollRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    scrollRef.current?.scrollTo({ top: scrollRef.current.scrollHeight });
  }, [session.cycles.length, session.cycles[session.cycles.length - 1]?.assistantText]);

  if (!open) return null;

  const canSend =
    input.trim().length > 0 &&
    !session.sending &&
    session.settingsReady &&
    Boolean(session.settingsData?.ai_model);

  function handleSend() {
    const text = input;
    setInput("");
    void session.sendMessage(text);
  }

  return (
    <div className="flex h-full w-96 shrink-0 flex-col border-l bg-background">
      <div className="flex items-center gap-2 border-b px-3 py-2">
        <MessageSquare className="size-4 text-muted-foreground" />
        <span className="text-sm font-medium text-muted-foreground">AI Chat</span>
        <Button
          variant="ghost"
          size="icon-sm"
          className="ml-auto"
          onClick={() => setShowHistory((v) => !v)}
          aria-label="Conversation history"
        >
          <History className="size-3.5" />
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          onClick={() => {
            session.newConversation();
            setShowHistory(false);
          }}
          aria-label="New conversation"
        >
          <Plus className="size-3.5" />
        </Button>
        <Button variant="ghost" size="icon-sm" onClick={() => setOpen(false)} aria-label="Close chat">
          <X className="size-3.5" />
        </Button>
      </div>

      {showHistory && (
        <ConversationHistory
          conversations={session.conversations.data ?? []}
          onSelect={(id) => {
            void session.selectConversation(id);
            setShowHistory(false);
          }}
          onDelete={(id) => void session.deleteConversation(id)}
        />
      )}

      {session.settingsReady && !session.settingsData?.ai_model && (
        <div className="flex items-center gap-1.5 border-b bg-amber-500/10 px-3 py-1.5 text-xs text-amber-700 dark:text-amber-400">
          <TriangleAlert className="size-3.5 shrink-0" />
          No AI model selected. Pick one in Settings before chatting.
        </div>
      )}

      <div ref={scrollRef} className="flex-1 space-y-3 overflow-y-auto px-3 py-3">
        {session.loadingConversation ? (
          <div className="text-xs text-muted-foreground">Loading conversation...</div>
        ) : session.cycles.length === 0 ? (
          <div className="flex h-full items-center justify-center px-4 text-center text-xs text-muted-foreground">
            Ask about bazaar prices, recipes, forge profit, your profile, or anything else this
            app tracks. Numbers always come from a real tool call, never memory.
          </div>
        ) : (
          session.cycles.map((c) => <CycleBlock key={c.id} cycle={c} />)
        )}
      </div>

      {session.blockedReason && (
        <div className="flex items-center gap-1.5 border-t bg-destructive/10 px-3 py-1.5 text-xs text-destructive">
          <TriangleAlert className="size-3.5 shrink-0" />
          {session.blockedReason}
        </div>
      )}

      <div className="flex items-center gap-1.5 border-t px-3 py-1.5 text-xs text-muted-foreground">
        <label className="flex items-center gap-1.5">
          <input
            type="checkbox"
            checked={session.attachProfile}
            onChange={(e) => session.setAttachProfile(e.target.checked)}
            className="size-3.5 accent-primary"
          />
          <User className="size-3.5" />
          Attach my profile as context
        </label>
        {session.attachProfile && !session.settingsData?.default_ign && (
          <span className="text-amber-600 dark:text-amber-400">(set a default IGN in Settings)</span>
        )}
      </div>

      <div className="flex items-end gap-2 border-t p-2">
        <Textarea
          value={input}
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              if (canSend) handleSend();
            }
          }}
          placeholder="Ask about prices, recipes, your profile..."
          className={cn("min-h-9 flex-1 resize-none text-sm")}
          rows={1}
        />
        <Button size="icon-sm" disabled={!canSend} onClick={handleSend} aria-label="Send">
          <Send className="size-3.5" />
        </Button>
      </div>
    </div>
  );
}
