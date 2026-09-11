-- Adds the wiki article's own last-edit date to the cache, separate from
-- `fetched_at` (when *we* cached it). Mirrors `guides.source_date` vs
-- `guides.ingested_at` (SPEC.md §4 M6) -- same distinction, same reason:
-- CLAUDE.md rule 4 requires provenance on non-deterministic content, and
-- "when did we cache this" is not the same claim as "when was this last
-- true on the wiki."
--
-- Appended rather than folded into 0008_wiki_cache -- that migration is
-- already applied on real installs; migrations are append-only (CLAUDE.md).
ALTER TABLE wiki_cache ADD COLUMN source_date INTEGER;
