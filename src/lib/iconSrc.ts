import { convertFileSrc } from "@tauri-apps/api/core";

/** Turns a locally-cached icon's absolute filesystem path (from `ingest::icons`
 * via `RecipeNode`/`ItemSummary`) into a URL the webview can load. `null` in,
 * `null` out — callers render nothing rather than a broken image. */
export function iconSrc(iconPath: string | null): string | null {
  if (!iconPath) return null;
  return convertFileSrc(iconPath);
}
