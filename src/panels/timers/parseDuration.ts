const TOKEN_RE = /(\d+)\s*(d|h|m|s)/gi;
const UNIT_SECONDS: Record<string, number> = { d: 86_400, h: 3_600, m: 60, s: 1 };

/**
 * Parses a leading duration spec like `"45m"` / `"1h30m"` / `"2d"` off the
 * front of `input`, returning the duration in seconds and whatever text
 * follows it (the timer's label). Returns `null` if `input` doesn't start
 * with at least one recognized duration token -- the caller (palette /
 * create-timer form) treats that as "not a valid duration yet" rather than
 * guessing a default.
 */
export function parseLeadingDuration(input: string): { seconds: number; rest: string } | null {
  const match = input.match(/^\s*((?:\d+\s*[dhms]\s*)+)(.*)$/i);
  if (!match) return null;
  const [, spec, rest] = match;

  let seconds = 0;
  for (const token of spec.matchAll(TOKEN_RE)) {
    seconds += Number(token[1]) * UNIT_SECONDS[token[2].toLowerCase()];
  }
  if (seconds <= 0) return null;
  return { seconds, rest: rest.trim() };
}
