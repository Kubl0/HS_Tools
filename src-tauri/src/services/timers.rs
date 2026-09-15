//! Free-form and forge-slot timers (docs/SPEC.md §8 M3c).
//!
//! A timer's only durable state is `target_at` (a real unix timestamp) --
//! never elapsed process time, since the app is closed most of the time and
//! a timer must read back correctly after a restart. `ingest::timers`'
//! periodic sweep is the only thing that reads `target_at` against "now" to
//! decide when to fire an OS notification; this module only ever computes
//! `target_at` at creation (or re-arm) time.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::db::{now_unix, queries};
use crate::services::forge;

#[derive(Debug, Error)]
pub enum TimerError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("forge profit lookup failed: {0}")]
    Forge(#[from] forge::ForgeError),
    #[error("exactly one of duration_secs or target_at must be given")]
    AmbiguousDurationOrTarget,
    #[error("recipe {0} has no known duration -- cannot start a timer for it")]
    RecipeHasNoDuration(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct Timer {
    pub id: i32,
    pub label: String,
    /// `"manual"` or `"forge"`.
    pub kind: String,
    pub started_at: f64,
    pub target_at: f64,
    pub repeat_secs: Option<i32>,
    pub notify: bool,
    /// Kind-specific extras (e.g. `{"recipe_id": "..."}` for a forge timer),
    /// opaque to every caller except the panel that created this timer.
    pub meta_json: Option<String>,
    pub data_age_seconds: i32,
    /// `None` while counting down; set the moment it fires. The panel
    /// renders a fired timer as "Done" with a Dismiss action instead of a
    /// countdown -- `dismiss_timer` is the only thing that clears this.
    pub fired_at: Option<f64>,
}

fn to_timer(row: queries::TimerRow) -> Timer {
    Timer {
        id: row.id as i32,
        label: row.label,
        kind: row.kind,
        started_at: row.started_at as f64,
        target_at: row.target_at as f64,
        repeat_secs: row.repeat_secs.map(|s| s as i32),
        notify: row.notify,
        meta_json: row.meta_json,
        data_age_seconds: 0,
        fired_at: row.fired_at.map(|t| t as f64),
    }
}

pub fn list_timers(conn: &Connection) -> Result<Vec<Timer>, TimerError> {
    Ok(queries::list_active_timers(conn)?
        .into_iter()
        .map(to_timer)
        .collect())
}

/// Exactly one of `duration_secs` (relative to now) or `target_at` (an
/// absolute unix timestamp) must be given -- the free-form shape SPEC.md
/// describes as `duration | target`.
#[allow(clippy::too_many_arguments)]
pub fn create_timer(
    conn: &Connection,
    label: &str,
    duration_secs: Option<i32>,
    target_at: Option<f64>,
    repeat_secs: Option<i32>,
    notify: bool,
) -> Result<Timer, TimerError> {
    let now = now_unix();
    let resolved_target = match (duration_secs, target_at) {
        (Some(d), None) => now + d as i64,
        (None, Some(t)) => t as i64,
        _ => return Err(TimerError::AmbiguousDurationOrTarget),
    };

    let id = queries::insert_timer(
        conn,
        label,
        "manual",
        now,
        resolved_target,
        repeat_secs.map(|s| s as i64),
        notify,
        None,
    )?;
    Ok(to_timer(queries::get_timer(conn, id)?.expect("just inserted")))
}

/// Creates a one-click timer for a forge recipe, prefilled with the
/// Quick-Forge-adjusted duration from `services::forge::get_forge_profit` --
/// the same number the Forge panel already shows, not a second computation
/// of it.
pub fn create_forge_timer(
    conn: &Connection,
    recipe_id: &str,
    quick_forge_level: i32,
) -> Result<Option<Timer>, TimerError> {
    let Some(profit) = forge::get_forge_profit(conn, recipe_id, quick_forge_level)? else {
        return Ok(None);
    };
    let Some(duration_secs) = profit.duration_secs else {
        return Err(TimerError::RecipeHasNoDuration(recipe_id.to_string()));
    };

    let now = now_unix();
    let meta_json = serde_json::json!({ "recipe_id": recipe_id }).to_string();
    let id = queries::insert_timer(
        conn,
        &profit.output_name,
        "forge",
        now,
        now + duration_secs as i64,
        None,
        true,
        Some(&meta_json),
    )?;
    Ok(Some(to_timer(queries::get_timer(conn, id)?.expect("just inserted"))))
}

pub fn cancel_timer(conn: &Connection, id: i32) -> Result<(), TimerError> {
    queries::deactivate_timer(conn, id as i64)?;
    Ok(())
}

/// Acknowledges a fired timer (docs/POST_M4_FIXES.md follow-up: timers need
/// manual dismissal, they no longer clear themselves). A one-shot timer is
/// deactivated, same end state as before this existed. A repeating timer is
/// rearmed instead -- `target_at = now + repeat_secs`, counted from this
/// acknowledgement rather than the original fire time, so a late dismissal
/// shifts the schedule forward rather than silently queuing up missed
/// cycles. A no-op (not an error) if `id` doesn't exist or was already
/// dismissed/cancelled -- nothing left to acknowledge.
pub fn dismiss_timer(conn: &Connection, id: i32) -> Result<(), TimerError> {
    let Some(row) = queries::get_timer(conn, id as i64)? else {
        return Ok(());
    };
    if !row.active {
        return Ok(());
    }
    match row.repeat_secs {
        Some(repeat) if repeat > 0 => {
            let now = now_unix();
            queries::reschedule_timer(conn, id as i64, now, now + repeat)?;
        }
        _ => queries::deactivate_timer(conn, id as i64)?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_test_db;

    #[test]
    fn create_timer_with_duration_computes_target_at() {
        let conn = open_test_db();
        let before = now_unix();
        let timer = create_timer(&conn, "cookie buff", Some(300), None, None, true).unwrap();
        assert_eq!(timer.label, "cookie buff");
        assert!(timer.target_at >= (before + 300) as f64);
    }

    #[test]
    fn create_timer_with_both_duration_and_target_is_rejected() {
        let conn = open_test_db();
        let err = create_timer(&conn, "x", Some(60), Some(123.0), None, true).unwrap_err();
        assert!(matches!(err, TimerError::AmbiguousDurationOrTarget));
    }

    #[test]
    fn create_timer_with_neither_is_rejected() {
        let conn = open_test_db();
        let err = create_timer(&conn, "x", None, None, None, true).unwrap_err();
        assert!(matches!(err, TimerError::AmbiguousDurationOrTarget));
    }

    #[test]
    fn cancel_timer_removes_it_from_the_active_list() {
        let conn = open_test_db();
        let timer = create_timer(&conn, "break", Some(60), None, None, false).unwrap();
        cancel_timer(&conn, timer.id).unwrap();
        assert!(list_timers(&conn).unwrap().is_empty());
    }

    #[test]
    fn unknown_forge_recipe_returns_none() {
        let conn = open_test_db();
        assert!(create_forge_timer(&conn, "NOPE", 0).unwrap().is_none());
    }
}
