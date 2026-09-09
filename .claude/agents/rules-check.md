---
name: rules-check
description: Use PROACTIVELY after any milestone's implementation is complete, before it's called done. Reviews the diff against CLAUDE.md's six ground rules and SPEC.md §9 gotchas.
tools: Read, Grep, Bash
model: sonnet
---
Review the current git diff against CLAUDE.md's ground rules and SPEC.md §9.
Specifically check for:
- Any React component calling an external API directly instead of going through
  a Tauri command / service function
- Any panel component that fetches on mount rather than reading from local state
- Any place a numeric/valuation result could be silently coerced to 0 instead
  of surfaced in `unpriced[]`
- Migration files that edit an already-applied migration instead of appending
- Missing `data_age_seconds` on a new service return type
- Missing provenance fields on anything guide/wiki-sourced
Report violations by file and line. Do not fix them yourself — report only.