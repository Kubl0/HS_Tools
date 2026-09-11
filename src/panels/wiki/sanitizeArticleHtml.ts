import DOMPurify from "dompurify";

// Best-effort chrome/ad stripping for MediaWiki `action=parse&prop=text`
// output (docs/SPEC.md §3.4). This is *not* verified against a live sample
// from either wiki -- it targets documented MediaWiki/Fandom conventions
// (edit-section links, navboxes, category footer, ad-class substrings). If
// a real article still shows leftover chrome, extend this list rather than
// assuming DOMPurify alone should have caught it -- DOMPurify's job is
// safety, not tidiness.
const CHROME_SELECTORS = [
  ".mw-editsection", // "[edit]" links -- not actionable in a read-only viewer
  ".navbox",
  ".navbox-styles",
  "#catlinks",
  ".mw-indicators",
  "[class*=\"ad-slot\" i]",
  "[class*=\"advert\" i]",
  ".fandom-community-header",
  ".page-header__actions",
];

/**
 * Strips known chrome/ad elements, then runs DOMPurify. Returns HTML safe
 * to render via `dangerouslySetInnerHTML`. Assigning `rawHtml` to
 * `.innerHTML` here does not execute any embedded `<script>` (inert per the
 * HTML spec when set this way) -- it's just how the chrome-selector removal
 * gets a DOM to query before DOMPurify's own pass.
 */
export function prepareArticleHtml(rawHtml: string): string {
  const container = document.createElement("div");
  container.innerHTML = rawHtml;

  for (const selector of CHROME_SELECTORS) {
    container.querySelectorAll(selector).forEach((el) => el.remove());
  }

  return DOMPurify.sanitize(container.innerHTML, {
    FORBID_TAGS: ["script", "style", "iframe", "object", "embed", "form"],
  });
}
