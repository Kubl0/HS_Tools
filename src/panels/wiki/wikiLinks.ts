// Hosts for the two community wikis (docs/SPEC.md §3.4). Article-path
// prefix differs by wiki, confirmed against real fetched article HTML:
// Fandom emits `/wiki/<title>` links (213/213 internal hrefs sampled);
// minecraft.wiki (wiki.gg) emits `/w/<title>` exclusively (650/650 sampled,
// zero `/wiki/`) -- `/wiki/<title>` still 301-redirects there, but the
// rendered article content itself never uses that form, so both prefixes
// must be recognized regardless of source or every internal link on
// minecraft.wiki falls through to "external" and opens the system browser
// instead of navigating in-panel.
const WIKI_HOSTS = ["hypixel-skyblock.fandom.com", "hypixelskyblock.minecraft.wiki"];
const ARTICLE_PATH_PREFIXES = ["/wiki/", "/w/"];

/**
 * If `href` points at an article on either wiki, returns its page title
 * (spaces, not underscores) so the caller can navigate in-panel instead of
 * following the link. Returns `null` for anything else (external sites,
 * `Special:`/action URLs handled the same as external, in-page `#anchor`
 * links) -- the caller opens those in the system browser instead.
 */
export function extractInternalWikiTitle(href: string): string | null {
  if (!href || href.startsWith("#")) return null;

  for (const prefix of ARTICLE_PATH_PREFIXES) {
    if (href.startsWith(prefix)) {
      return decodeTitle(href.slice(prefix.length));
    }
  }

  try {
    const url = new URL(href, "https://wiki-link-base.invalid");
    if (WIKI_HOSTS.includes(url.hostname)) {
      for (const prefix of ARTICLE_PATH_PREFIXES) {
        if (url.pathname.startsWith(prefix)) {
          return decodeTitle(url.pathname.slice(prefix.length));
        }
      }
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
