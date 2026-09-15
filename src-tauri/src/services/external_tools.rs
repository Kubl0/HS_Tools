//! `list_external_tools` (docs/SPEC.md §0 rule 5, §5, §8 M5).
//!
//! A separate config file from `src/panels/external/externalTools.ts`
//! (M3b), not a shared source -- that one drives palette commands/panel
//! routing (needs `url`/`command`/`panelId`), this one drives what the AI
//! tells the user about a panel it cannot see into (needs a
//! model-facing description of what it covers and when to redirect).
//! Keep both in sync by hand when a tool is added; they answer different
//! questions about the same panel.

use serde::{Deserialize, Serialize};

const EXTERNAL_TOOLS_JSON: &str = include_str!("../../config/external_tools.json");

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, schemars::JsonSchema)]
pub struct ExternalTool {
    pub id: String,
    pub name: String,
    pub covers: String,
    pub when_to_use: String,
    /// Static config, never stale -- always `0`. Present for consistency
    /// with every other service return type (§5: "every return type
    /// carries a `data_age_seconds` field"), not because this one can ever
    /// actually go stale.
    pub data_age_seconds: i32,
}

#[derive(Debug, Deserialize)]
struct ExternalToolConfigRow {
    id: String,
    name: String,
    covers: String,
    when_to_use: String,
}

pub fn list_external_tools() -> Vec<ExternalTool> {
    let rows: Vec<ExternalToolConfigRow> =
        serde_json::from_str(EXTERNAL_TOOLS_JSON).unwrap_or_default();
    rows.into_iter()
        .map(|r| ExternalTool {
            id: r.id,
            name: r.name,
            covers: r.covers,
            when_to_use: r.when_to_use,
            data_age_seconds: 0,
        })
        .collect()
}
