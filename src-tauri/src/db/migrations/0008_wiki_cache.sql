-- Article HTML cache for the community MediaWiki sources (docs/SPEC.md §3.4,
-- §8 M3). `source` distinguishes which wiki ('fandom' / 'mcwiki') since the
-- same title can exist independently -- and differ -- on each one.
--
-- `html` is the raw `action=parse&prop=text` output, unsanitized.
-- Sanitization (DOMPurify), Fandom chrome stripping, and internal-link
-- rewriting all happen at render time in the Wiki panel, not here, so a fix
-- to that logic doesn't require busting the cache.
CREATE TABLE IF NOT EXISTS wiki_cache (
    source TEXT NOT NULL,
    title TEXT NOT NULL,
    html TEXT NOT NULL,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY (source, title)
);
