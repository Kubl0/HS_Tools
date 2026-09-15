//! AI chat backend (docs/SPEC.md §6, §8 M5).
//!
//! `provider` talks to whichever chat provider the user has configured
//! (Ollama by default -- local, zero cost, no external network dependency
//! for the app's own core; an OpenAI-compatible endpoint like OpenRouter or
//! native Anthropic as opt-in alternatives, §10 "AI provider default").
//! `tools` describes the AI-facing tool surface (name, description,
//! JSON-Schema input shape) derived from real service-layer types via
//! `schemars`, never hand-duplicated. Tool *execution* has no separate
//! registry here -- the frontend invokes the exact same `#[tauri::command]`s
//! `commands.rs` already exposes, by name, since a tool's name is that
//! command's name (§5: "keep names stable").

pub mod provider;
pub mod tools;
