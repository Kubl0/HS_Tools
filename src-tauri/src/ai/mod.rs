//! AI chat backend (docs/SPEC.md §6, §8 M5).
//!
//! `provider` talks to whichever chat provider the user has configured
//! (Ollama by default -- local, zero cost, no external network dependency
//! for the app's own core; an OpenAI-compatible endpoint like OpenRouter or
//! native Anthropic as opt-in alternatives, §10 "AI provider default").

pub mod provider;
