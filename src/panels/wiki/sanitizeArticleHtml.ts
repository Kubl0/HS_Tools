import DOMPurify from "dompurify";

// Verified against real `action=parse&prop=text` output fetched from both
// wikis (an Enchanting-article sample from each, docs/SPEC.md §8 M3 notes).
// No ad-related class ever appears in either sample -- Fandom's ads are
// injected client-side by its page shell, entirely outside what
// `action=parse` ever returns, so the ad-class matchers below are
// speculative defensive insurance, not something actually observed.
// `.mw-editsection` and `.navbox`/`.navbox-styles` ARE real, confirmed
// present on both wikis, and do render visible clutter ("[edit]" links,
// navigation tables) without stripping. `#catlinks`/Fandom page-chrome
// classes were checked for and never appear in `prop=text` output -- kept
// out rather than left as unverified cruft.
const CHROME_SELECTORS = [
  ".mw-editsection", // "[edit]" links -- not actionable in a read-only viewer
  ".navbox",
  ".navbox-styles",
  ".mw-indicators",
  "[class*=\"ad-slot\" i]", // defensive: never observed, cheap to keep
  "[class*=\"advert\" i]", // defensive: never observed, cheap to keep
  // Post-M4 §2 find: minecraft.wiki (wiki.gg) emits one or more
  // `<pre class="machine-metadata ... navigation-not-searchable">` blocks
  // per article -- raw JSON arrays (nav/search index hints for the wiki's
  // own tooling) never meant to render. wiki.gg's own site CSS hides them;
  // we never load that CSS, so a `<pre>` (no-wrap by definition) holding a
  // single-line JSON array of dozens of item names renders as a ~13,000px
  // unwrapped block. Confirmed live via CDP on a real article (Hyperion,
  // minecraft.wiki): every block-level ancestor up to `.wiki-article`
  // inherited that same scrollWidth, and it broke `float: right` on the
  // infobox in the same article, since the float positions against that
  // same oversized containing block.
  ".machine-metadata",
];

// Origins to resolve root-relative resource URLs against, per source id
// (matches `ingest::wiki::SOURCE_FANDOM`/`SOURCE_MCWIKI` on the Rust side).
// Needed because minecraft.wiki emits root-relative image paths
// (`/images/...`, confirmed against a real fetch) that 404 against our own
// app origin unless resolved against the wiki's own host.
const SOURCE_ORIGINS: Record<string, string> = {
  fandom: "https://hypixel-skyblock.fandom.com",
  mcwiki: "https://hypixelskyblock.minecraft.wiki",
};

/**
 * Promotes lazyload images to their real source, resolves relative resource
 * URLs, strips known chrome, then runs DOMPurify. Returns HTML safe to
 * render via `dangerouslySetInnerHTML`. Assigning `rawHtml` to `.innerHTML`
 * here does not execute any embedded `<script>` (inert per the HTML spec
 * when set this way) -- it's just how this preprocessing gets a DOM to
 * query before DOMPurify's own pass.
 */
export function prepareArticleHtml(rawHtml: string, source: string): string {
  const container = document.createElement("div");
  container.innerHTML = rawHtml;
  const origin = SOURCE_ORIGINS[source];

  // Fandom lazyloads most images (confirmed: 166/171 `<img>` on a real
  // article) -- `src` is a 1x1 base64 placeholder GIF, the real URL sits in
  // `data-src`, swapped in by Fandom's own JS that we never load. Without
  // this, most images on a Fandom article render blank.
  container.querySelectorAll("img[data-src]").forEach((img) => {
    const realSrc = img.getAttribute("data-src");
    if (realSrc) img.setAttribute("src", realSrc);
  });

  if (origin) {
    container.querySelectorAll("img[src]").forEach((img) => {
      const src = img.getAttribute("src");
      if (src?.startsWith("/") && !src.startsWith("//")) {
        img.setAttribute("src", origin + src);
      }
    });
  }

  // Fandom's image CDN (static.wikia.nocookie.net) enforces Referer-based
  // hotlink protection: confirmed live -- the exact same URL returns 200
  // with no Referer or one from fandom.com itself, and 404 with a Referer
  // from our own app origin. Every image needs `referrerpolicy="no-referrer"`
  // or the vast majority of images on a Fandom article 404 silently.
  container.querySelectorAll("img").forEach((img) => {
    img.setAttribute("referrerpolicy", "no-referrer");
  });

  for (const selector of CHROME_SELECTORS) {
    container.querySelectorAll(selector).forEach((el) => el.remove());
  }

  return DOMPurify.sanitize(container.innerHTML, {
    FORBID_TAGS: ["script", "style", "iframe", "object", "embed", "form"],
    ADD_ATTR: ["referrerpolicy"],
  });
}
