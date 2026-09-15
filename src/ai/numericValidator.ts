// Numeric grounding validator (docs/SPEC.md §6, §8 M5).
//
// A soft safety net, not a hard blocker (CLAUDE.md rule 1 is enforced by the
// system prompt + tool loop; this catches the case where a local 7B model
// ignores that instruction anyway -- the 5a reliability test's one miss
// showed exactly that risk class). Runs once per finished turn, right where
// the `Done` event is parsed (`chatLoop.ts`): pulls every number-looking
// token out of the model's final answer text and checks each one against the
// turn's allowed sources. A number that matches none of them is flagged --
// never dropped, rewritten, or used to block the answer.
//
// Deliberately self-contained (no imports) so it can be exercised with a
// plain `node --experimental-strip-types` script -- this project has no JS
// test runner yet (package.json has none, and CLAUDE.md's "UI does not need
// test coverage yet" note only covers the UI layer, not this logic module),
// so that's the same "prove it works when the normal test path isn't
// available" approach the Rust side uses for temp `[[bin]]` targets.

export interface NumberFlag {
  /** Exact substring matched in the final text, as written (e.g. "5.2M", "1,234,567"). */
  raw: string;
  /** Normalized numeric value the token parsed to. */
  value: number;
  /** Character offset range in the final text, for a future UI to underline/badge. */
  start: number;
  end: number;
}

export interface ValidatorSources {
  /**
   * Raw JSON strings of every `ChatTurn::ToolResult.content` produced by a
   * successful (non-`is_error`) tool call in this turn. A tool call that
   * errored proves nothing was actually read, so its content is not a valid
   * grounding source -- callers should filter those out before passing this
   * in (`chatLoop.ts` does).
   */
  toolResultsJson: string[];
  /** This turn's literal user message text -- numbers the user supplied themselves are always legitimate ("is 200M a good price for X"). */
  userMessageText: string;
  /**
   * Text/JSON of the attached-profile context, when the user has the
   * "attach profile" toggle on (SPEC §6, still 5c's job to wire up). Another
   * legitimate source: a number the model is just reading back from the
   * player's own profile summary isn't a fabrication. Optional because
   * nothing populates it yet.
   */
  profileContextText?: string;
}

export interface ValidatorOptions {
  /**
   * Relative-difference tolerance for a token that looks hand-rounded (a
   * magnitude suffix like "M"/"tys" with few significant digits, e.g. "5M",
   * "~200k") -- the model rounding 5,234,110 to "5M" is not a fabrication.
   * Default 5%.
   */
  roundedToleranceRatio: number;
  /**
   * Tolerance for a token that looks like a full precise figure (no
   * suffix, comma-grouped or many digits, e.g. "5,234,110") -- expected to
   * match a source almost exactly. Default 0.5%.
   */
  preciseToleranceRatio: number;
  /**
   * Bare integers below this magnitude, with no magnitude suffix and no
   * thousands-grouping, are skipped entirely -- generic small counts ("2
   * items", "step 3", "50%", "10 minutes") are not the kind of quantitative
   * claim this validator exists to check (CLAUDE.md rule 1 is about
   * SkyBlock economic figures, which are essentially never under four
   * digits), and treating every small integer as a claim needing a source
   * would swamp the signal in false positives. Default 1000.
   */
  minValue: number;
}

const DEFAULT_OPTIONS: ValidatorOptions = {
  roundedToleranceRatio: 0.05,
  preciseToleranceRatio: 0.005,
  minValue: 1000,
};

// English + Polish magnitude words the community actually uses for coin
// amounts in this app's target chat language mix (see the 5a reliability
// test: "mix of Polish/English, matching how the app's actual user talks to
// it"). Longest-first within each magnitude so e.g. "tysięcy" isn't cut off
// by a shorter alternate matching first.
const SUFFIX_MULTIPLIERS: Array<[string, number]> = [
  ["tysięcy", 1e3],
  ["tysiecy", 1e3],
  ["tysiące", 1e3],
  ["tysiace", 1e3],
  ["tysiąc", 1e3],
  ["tysiac", 1e3],
  ["tys.", 1e3],
  ["tys", 1e3],
  ["milionów", 1e6],
  ["milionow", 1e6],
  ["miliony", 1e6],
  ["milion", 1e6],
  ["mln", 1e6],
  ["miliardów", 1e9],
  ["miliardow", 1e9],
  ["miliardy", 1e9],
  ["miliard", 1e9],
  ["mld", 1e9],
  ["bn", 1e9],
  ["b", 1e9],
  ["k", 1e3],
  ["m", 1e6],
];

// Sorted longest-first so the regex alternation tries "milionów" before "m".
const SUFFIX_ALTERNATION = SUFFIX_MULTIPLIERS.map(([s]) => s.replace(/\./g, "\\."))
  .sort((a, b) => b.length - a.length)
  .join("|");

const NUMBER_TOKEN_RE = new RegExp(
  `(\\d{1,3}(?:,\\d{3})+(?:\\.\\d+)?|\\d+(?:\\.\\d+)?)\\s*(${SUFFIX_ALTERNATION})?\\b`,
  "gi",
);

// Stripped out *before* number extraction so ISO dates/timestamps don't get
// picked up as bare (unsourced) numbers -- "2026-09-15" is not an economic
// claim. Deliberately narrow (exact ISO shapes only); prose dates like "15
// września" still get parsed as a plain number and rely on the
// calendar-year exclusion below.
const DATE_TIME_RE = /\b\d{4}-\d{2}-\d{2}(?:[T ]\d{2}:\d{2}(?::\d{2})?)?\b|\b\d{1,2}:\d{2}(?::\d{2})?\b/g;

function parseSuffixMultiplier(suffix: string | undefined): number {
  if (!suffix) return 1;
  const lower = suffix.toLowerCase();
  const match = SUFFIX_MULTIPLIERS.find(([s]) => s === lower);
  return match ? match[1] : 1;
}

/**
 * A token counts as "hand-rounded" (wider tolerance) when it carries a
 * magnitude suffix and has 3 or fewer significant digits before it (e.g.
 * "5M", "5.2M", "200k") -- the model chose to round, so exact-match isn't
 * the right bar. A bare comma-grouped figure with no suffix ("5,234,110")
 * is treated as precise instead, even though it's also arguably "rounded"
 * in some looser sense -- it carries far more precision than a suffix form
 * ever could, so it should still be held close to its source.
 */
function isRoundedFigure(digitsPart: string, suffix: string | undefined): boolean {
  if (!suffix) return false;
  const sigDigits = digitsPart.replace(/[.,]/g, "").replace(/^0+/, "") || "0";
  return sigDigits.length <= 3;
}

function normalizeDigits(digitsPart: string): number {
  // Assumes the English/game convention this app's numbers already use
  // elsewhere (comma thousands separator, dot decimal point) -- SkyBlock
  // price displays and this codebase's own formatting follow that
  // convention regardless of UI language, so this is a stated assumption,
  // not a locale guess.
  return parseFloat(digitsPart.replace(/,/g, ""));
}

interface CandidateNumber {
  raw: string;
  value: number;
  start: number;
  end: number;
  rounded: boolean;
}

const CALENDAR_YEAR_MIN = 1900;
const CALENDAR_YEAR_MAX = 2100;

function extractCandidateNumbers(text: string): CandidateNumber[] {
  const masked = text.replace(DATE_TIME_RE, (m) => " ".repeat(m.length));
  const out: CandidateNumber[] = [];
  for (const m of masked.matchAll(NUMBER_TOKEN_RE)) {
    const digitsPart = m[1];
    const suffix = m[2];
    const value = normalizeDigits(digitsPart) * parseSuffixMultiplier(suffix);
    if (!Number.isFinite(value)) continue;

    // Bare 4-digit integer with no suffix and no grouping, in a plausible
    // calendar-year range -- almost certainly a year, not a coin amount, and
    // the "no SkyBlock price is a bare ~2000" heuristic makes this a safe
    // exclusion (see ValidatorOptions.minValue's doc comment for the
    // broader reasoning).
    if (!suffix && !digitsPart.includes(",") && !digitsPart.includes(".") && value >= CALENDAR_YEAR_MIN && value <= CALENDAR_YEAR_MAX) {
      continue;
    }

    out.push({
      raw: m[0].trim(),
      value,
      start: m.index ?? 0,
      end: (m.index ?? 0) + m[0].length,
      rounded: isRoundedFigure(digitsPart, suffix),
    });
  }
  return out;
}

/** Pulls numeric values out of one source's text -- reused for tool-result JSON, user text, and profile text alike. */
function extractSourceValues(text: string): number[] {
  return extractCandidateNumbers(text).map((c) => c.value);
}

/** Recursively collects every numeric leaf in a parsed JSON value -- exact values, not text-parsed, so e.g. `5234110` matches even though it would never appear written as "5234110" in prose. */
function collectJsonNumbers(value: unknown, out: number[]): void {
  if (typeof value === "number" && Number.isFinite(value)) {
    out.push(value);
  } else if (Array.isArray(value)) {
    for (const v of value) collectJsonNumbers(v, out);
  } else if (value && typeof value === "object") {
    for (const v of Object.values(value)) collectJsonNumbers(v, out);
  } else if (typeof value === "string") {
    // A tool result can carry a pre-formatted numeric string in a field
    // (e.g. a display label) -- extract those too rather than only exact
    // JSON-number leaves.
    for (const v of extractSourceValues(value)) out.push(v);
  }
}

function buildSourceValues(sources: ValidatorSources): number[] {
  const values: number[] = [];
  for (const json of sources.toolResultsJson) {
    try {
      collectJsonNumbers(JSON.parse(json), values);
    } catch {
      // Not valid JSON (a tool error message, plain text, etc.) -- fall
      // back to text extraction so numbers in it still count as sourced.
      values.push(...extractSourceValues(json));
    }
  }
  values.push(...extractSourceValues(sources.userMessageText));
  if (sources.profileContextText) {
    values.push(...extractSourceValues(sources.profileContextText));
  }
  return values;
}

function isGrounded(candidate: CandidateNumber, sourceValues: number[], opts: ValidatorOptions): boolean {
  const tolerance = candidate.rounded ? opts.roundedToleranceRatio : opts.preciseToleranceRatio;
  for (const source of sourceValues) {
    const denom = Math.max(Math.abs(candidate.value), Math.abs(source), 1);
    if (Math.abs(candidate.value - source) / denom <= tolerance) return true;
  }
  return false;
}

/**
 * Returns every number in `finalText` that doesn't match any allowed source
 * within tolerance. Empty array means nothing suspicious -- callers should
 * treat that as "no flag to show", never surface an empty-array badge.
 */
export function findUngroundedNumbers(
  finalText: string,
  sources: ValidatorSources,
  options?: Partial<ValidatorOptions>,
): NumberFlag[] {
  const opts: ValidatorOptions = { ...DEFAULT_OPTIONS, ...options };
  const candidates = extractCandidateNumbers(finalText).filter((c) => c.value >= opts.minValue);
  if (candidates.length === 0) return [];

  const sourceValues = buildSourceValues(sources);
  const flags: NumberFlag[] = [];
  for (const c of candidates) {
    if (!isGrounded(c, sourceValues, opts)) {
      flags.push({ raw: c.raw, value: c.value, start: c.start, end: c.end });
    }
  }
  return flags;
}
