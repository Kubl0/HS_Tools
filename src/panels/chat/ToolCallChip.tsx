import { useState } from "react";
import { ChevronDown, ChevronRight, Loader2, TriangleAlert, Wrench } from "lucide-react";
import { cn } from "cn";
import type { ChipState } from "./useChatSession";

const RESULT_PREVIEW_LENGTH = 220;

function formatArgs(argumentsJson: string): string {
  try {
    return JSON.stringify(JSON.parse(argumentsJson), null, 2);
  } catch {
    return argumentsJson;
  }
}

function formatResult(resultJson: string): string {
  try {
    return JSON.stringify(JSON.parse(resultJson), null, 2);
  } catch {
    return resultJson;
  }
}

/** One collapsible chip per tool call -- name + args + a truncated result by
 * default, so the user can see what was queried without reading raw JSON,
 * and can expand for the full picture (docs/SPEC.md §6, §8 M5 5c). */
export function ToolCallChip({ chip }: { chip: ChipState }) {
  const [expanded, setExpanded] = useState(false);
  const resultPreview = chip.resultJson
    ? chip.resultJson.length > RESULT_PREVIEW_LENGTH
      ? `${chip.resultJson.slice(0, RESULT_PREVIEW_LENGTH)}...`
      : chip.resultJson
    : null;

  return (
    <div className="rounded-sm border border-border/60 bg-muted/20 text-xs">
      <button
        type="button"
        onClick={() => setExpanded((v) => !v)}
        className="flex w-full items-center gap-1.5 px-2 py-1 text-left hover:bg-muted/40"
      >
        {expanded ? (
          <ChevronDown className="size-3 shrink-0 text-muted-foreground" />
        ) : (
          <ChevronRight className="size-3 shrink-0 text-muted-foreground" />
        )}
        <Wrench className="size-3 shrink-0 text-muted-foreground" />
        <span className="font-mono font-medium">{chip.name}</span>
        {!chip.done ? (
          <Loader2 className="ml-auto size-3 shrink-0 animate-spin text-muted-foreground" />
        ) : chip.isError ? (
          <TriangleAlert className="ml-auto size-3 shrink-0 text-destructive" />
        ) : null}
        {!expanded && resultPreview && (
          <span className="min-w-0 flex-1 truncate text-muted-foreground">{resultPreview}</span>
        )}
      </button>
      {expanded && (
        <div className="space-y-1.5 border-t border-border/60 px-2 py-1.5">
          <div>
            <div className="mb-0.5 text-[10px] uppercase tracking-wide text-muted-foreground">
              Arguments
            </div>
            <pre className="max-h-32 overflow-auto whitespace-pre-wrap break-all font-mono text-[11px]">
              {formatArgs(chip.argumentsJson)}
            </pre>
          </div>
          {chip.resultJson && (
            <div>
              <div
                className={cn(
                  "mb-0.5 text-[10px] uppercase tracking-wide",
                  chip.isError ? "text-destructive" : "text-muted-foreground",
                )}
              >
                {chip.isError ? "Error result" : "Result"}
              </div>
              <pre className="max-h-48 overflow-auto whitespace-pre-wrap break-all font-mono text-[11px]">
                {formatResult(chip.resultJson)}
              </pre>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
