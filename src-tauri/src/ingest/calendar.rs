//! SkyBlock calendar event seeding (docs/SPEC.md §8 M3c).
//!
//! Each event is stored as a *rule* (`{anchor_sb_day_of_epoch,
//! interval_sb_days, duration_sb_days}`), not a precomputed list of
//! occurrences -- `services::calendar` derives the next occurrence(s) from
//! the rule at read time. The rule numbers themselves come from a direct
//! reading of the Hypixel SkyBlock Fandom wiki (Dark Auction, Jacob's
//! Farming Contest, Bank, Traveling Zoo, Mayor Election and Calendar and
//! Events pages), not from memory -- see each row's `note` in
//! `config/calendar_events.json` for the derivation and source page.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::db::queries;

const CALENDAR_CONFIG_JSON: &str = include_str!("../../config/calendar_events.json");

#[derive(Debug, Error)]
pub(crate) enum CalendarConfigError {
    #[error("failed to parse config/calendar_events.json: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
}

#[derive(Debug, Deserialize)]
struct CalendarConfigRow {
    id: String,
    name: String,
    anchor_sb_day_of_epoch: i64,
    interval_sb_days: i64,
    duration_sb_days: f64,
    notify_lead_secs: i32,
    #[allow(dead_code)] // documents provenance in the config file, not read back
    source: String,
    /// `"YYYY-MM-DD"`, or `null` when not verified.
    verified_at: Option<String>,
    #[allow(dead_code)] // documents derivation in the config file, not read back
    note: Option<String>,
    /// Short, plain-language caveat surfaced directly in the Timers panel --
    /// unlike `note` above, this one *is* read back. Only set for events
    /// whose modeled window differs from what a player would intuitively
    /// expect (see docs/SPEC.md M3c notes).
    #[serde(default)]
    ui_note: Option<String>,
}

/// Days from the civil-calendar epoch (1970-01-01) for a `(y, m, d)` date,
/// via Howard Hinnant's `days_from_civil` algorithm -- same approach as
/// `ingest::forge`'s copy (kept separate rather than shared: each ingest
/// module's config-parsing is self-contained, matching that module's
/// existing pattern).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146097 + doe - 719468
}

fn parse_verified_at(s: &str) -> Option<i64> {
    let mut parts = s.splitn(3, '-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    Some(days_from_civil(y, m, d) * 86400)
}

/// `rule_json` shape consumed by `services::calendar` -- kept in its own
/// small struct here (rather than importing from `services::calendar`) so
/// this module only depends on `db`, per CLAUDE.md's `ingest -> db ->
/// services` layering.
#[derive(Serialize)]
struct EventRule {
    anchor_sb_day_of_epoch: i64,
    interval_sb_days: i64,
    duration_sb_days: f64,
}

fn load_config() -> Result<Vec<CalendarConfigRow>, CalendarConfigError> {
    Ok(serde_json::from_str(CALENDAR_CONFIG_JSON)?)
}

/// Upserts `config/calendar_events.json` into the `calendar_events` table.
/// Called once at startup (`lib.rs` `setup()`), before any read of the
/// table -- cheap enough (8 rows) to just always re-run rather than
/// version-gate it, and `upsert_calendar_events` preserves each row's
/// `enabled` flag across re-seeds.
pub fn seed(conn: &mut Connection) -> Result<(), CalendarConfigError> {
    let config = load_config()?;
    let rows: Vec<queries::CalendarEventRow> = config
        .into_iter()
        .map(|c| {
            let rule = EventRule {
                anchor_sb_day_of_epoch: c.anchor_sb_day_of_epoch,
                interval_sb_days: c.interval_sb_days,
                duration_sb_days: c.duration_sb_days,
            };
            queries::CalendarEventRow {
                id: c.id,
                name: c.name,
                rule_json: serde_json::to_string(&rule).expect("EventRule always serializes"),
                notify_lead_secs: c.notify_lead_secs,
                enabled: true, // only used as the seed default -- upsert preserves the existing value
                verified_at: c.verified_at.as_deref().and_then(parse_verified_at),
                ui_note: c.ui_note,
            }
        })
        .collect();

    let count = rows.len();
    queries::upsert_calendar_events(conn, &rows)?;
    tracing::info!(count, "calendar events seeded");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_parses_and_every_row_has_a_source() {
        let config = load_config().unwrap();
        assert_eq!(config.len(), 8);
        for row in &config {
            assert!(!row.source.is_empty(), "{} has an empty source", row.id);
            assert!(row.verified_at.is_some(), "{} has no verified_at", row.id);
        }
    }

    #[test]
    fn only_scope_diverging_events_carry_a_ui_note() {
        let config = load_config().unwrap();
        let with_note: Vec<&str> = config
            .iter()
            .filter(|r| r.ui_note.is_some())
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(with_note, vec!["mayor_election", "jerrys_workshop"]);
    }

    #[test]
    fn seed_inserts_all_rows_and_preserves_enabled_on_reseed() {
        let mut conn = crate::db::open_test_db();
        seed(&mut conn).unwrap();
        let rows = queries::all_calendar_events(&conn).unwrap();
        assert_eq!(rows.len(), 8);
        assert!(rows.iter().all(|r| r.enabled));

        queries::set_calendar_event_enabled(&conn, "dark_auction", false).unwrap();
        seed(&mut conn).unwrap();
        let rows = queries::all_calendar_events(&conn).unwrap();
        let da = rows.iter().find(|r| r.id == "dark_auction").unwrap();
        assert!(!da.enabled, "re-seeding must not silently re-enable a disabled event");
    }
}
