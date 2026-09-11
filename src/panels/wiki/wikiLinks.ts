// Hosts for the two community wikis (docs/SPEC.md §3.4). Both use the
// standard MediaWiki `/wiki/$1` article path, so a rendered article's own
// links are either site-relative (`/wiki/Foo`) or fully-qualified against
// one of these hosts.
const WIKI_HOSTS = ["hypixel-skyblock.fandom.com", "hypixelskyblock.minecraft.wiki"];

/**
 * If `href` points at an article on either wiki, returns its page title
 * (spaces, not underscores) so the caller can navigate in-panel instead of
 * following the link. Returns `null` for anything else (external sites,
 * `Special:`/action URLs handled the same as external, in-page `#anchor`
 * links) -- the caller opens those in the system browser instead.
 */
export function extractInternalWikiTitle(href: string): string | null {
  if (!href || href.startsWith("#")) return null;

  if (href.startsWith("/wiki/")) {
    return decodeTitle(href.slice("/wiki/".length));
  }

  try {
    const url = new URL(href, "https://wiki-link-base.invalid");
    if (WIKI_HOSTS.includes(url.hostname) && url.pathname.startsWith("/wiki/")) {
      return decodeTitle(url.pathname.slice("/wiki/".length));
    }
  } catch {
    // Malformed href -- treat as external/no-op, not internal.
  }
  return null;
}

function decodeTitle(pathSegment: string): string {
  try {
    return decodeURIComponent(pathSegment).replace(/_/g, " ");
  } catch {
    return pathSegment.replace(/_/g, " ");
  }
}
