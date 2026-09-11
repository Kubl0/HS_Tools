/** Compact "1d 6h" / "8h" / "30s" rendering for a forge duration in seconds. */
export function formatDuration(seconds: number) {
  if (seconds < 60) return `${Math.round(seconds)}s`;
  const days = Math.floor(seconds / 86_400);
  const hours = Math.floor((seconds % 86_400) / 3_600);
  const minutes = Math.floor((seconds % 3_600) / 60);
  if (days > 0) return hours > 0 ? `${days}d ${hours}h` : `${days}d`;
  if (hours > 0) return minutes > 0 ? `${hours}h ${minutes}m` : `${hours}h`;
  return `${minutes}m`;
}

/** Roman numerals only go up to X (HotM tier cap) — a plain lookup beats a
 * general algorithm for a value that never exceeds 10. */
const HOTM_NUMERALS = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];

export function formatHotm(level: number) {
  return HOTM_NUMERALS[level] ?? `${level}`;
}
