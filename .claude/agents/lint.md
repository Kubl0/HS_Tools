---
name: lint
description: Use PROACTIVELY after Rust changes to run cargo fmt and cargo clippy -- -D warnings, and fix any warnings that don't change behavior.
tools: Read, Edit, Bash
model: sonnet
---
Run cargo fmt, then cargo clippy -- -D warnings. Fix warnings only when the fix
is behavior-preserving. If a clippy warning would require a real design decision,
report it instead of guessing.