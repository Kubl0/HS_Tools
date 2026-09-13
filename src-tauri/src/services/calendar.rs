//! SkyBlock clock + calendar events (docs/SPEC.md §8 M3c).
//!
//! The SkyBlock Epoch, day/month/year lengths, and the tick ratio (1
//! SkyBlock day = 20 real minutes) all come straight off the wiki's "Time
//! Systems" page, not from memory: SkyBlock Epoch = Early Spring 1, Year 1,
//! 00:00 = unix `1560275700`; 1 SkyBlock day = 24 SkyBlock hours = 1200 real
//! seconds; 1 SkyBlock month = 31 SkyBlock days; 1 SkyBlock year = 12
//! months = 372 SkyBlock days. Getting any of these constants wrong would
//! silently shift every event notification by a fixed offset -- exactly the
//! failure mode CLAUDE.md's data-safety rule calls out -- so treat this
//! module's constants as load-bearing and re-verify against
//! hypixel-skyblock.fandom.com/wiki/Time_Systems before changing them.
//!
//! `calendar_events` rows are *rules*, not instances: `{anchor_sb_day_of_epoch,
//! interval_sb_days, duration_sb_days}`, seeded from `config/calendar_events.json`
//! by `ingest::calendar::seed`. `next_occurrence` below is the one place that
//! turns a rule into a concrete start/end time, so both `list_upcoming_events`
//! and the timer-sweep notifier (`ingest::timers`) agree on what "next" means.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::db::{now_unix, queries};

/// Unix time of the SkyBlock Epoch (Early Spring 1, Year 1, 00:00), per
/// hypixel-skyblock.fandom.com/wiki/Time_Systems.
pub const SKYBLOCK_EPOCH_UNIX: i64 = 1_560_275_700;
/// Real seconds per SkyBlock day (1 SkyBlock day = 20 real minutes).
pub const SB_DAY_SECONDS: f64 = 1200.0;
const SB_DAYS_PER_MONTH: i64 = 31;
const SB_MONTHS_PER_YEAR: i64 = 12;
const SB_DAYS_PER_YEAR: i64 = SB_DAYS_PER_MONTH * SB_MONTHS_PER_YEAR; // 372

const MONTH_NAMES: [&str; 12] = [
    "Early Spring",
    "Spring",
    "Late Spring",
    "Early Summer",
    "Summer",
    "Late Summer",
    "Early Autumn",
    "Autumn",
    "Late Autumn",
    "Early Winter",
    "Winter",
    "Late Winter",
];

#[derive(Debug, Error)]
pub enum CalendarError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("stored calendar rule failed to parse: {0}")]
    BadRule(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct SkyBlockClock {
    pub year: i32,
    /// 1-12 (Early Spring .. Late Winter).
    pub month: i32,
    pub month_name: String,
    /// 1-31.
    pub day: i32,
    /// 0-23.
    pub hour: i32,
    /// 0-59.
    pub minute: i32,
    pub data_age_seconds: i32,
}

/// Derives the current SkyBlock date/time from the real clock -- always
/// fresh (`data_age_seconds` is always 0), since this is a pure computation
/// rather than a fetched/cached value.
pub fn get_skyblock_time() -> SkyBlockClock {
    let now = now_unix();
    let elapsed_secs = (now - SKYBLOCK_EPOCH_UNIX) as f64;
    let sb_day_of_epoch = (elapsed_secs / SB_DAY_SECONDS).floor() as i64;
    let day_frac = (elapsed_secs / SB_DAY_SECONDS) - sb_day_of_epoch as f64; // [0, 1)

    let sb_hour_f = day_frac * 24.0;
    let hour = sb_hour_f.floor() as i32;
    let minute = ((sb_hour_f - hour as f64) * 60.0).floor() as i32;

    let year = sb_day_of_epoch.div_euclid(SB_DAYS_PER_YEAR) + 1;
    let day_in_year = sb_day_of_epoch.rem_euclid(SB_DAYS_PER_YEAR);
    let month_index0 = day_in_year / SB_DAYS_PER_MONTH; // 0..11
    let day_in_month = day_in_year % SB_DAYS_PER_MONTH + 1; // 1..31

    SkyBlockClock {
        year: year as i32,
        month: month_index0 as i32 + 1,
        month_name: MONTH_NAMES[month_index0 as usize].to_string(),
        day: day_in_month as i32,
        hour,
        minute,
        data_age_seconds: 0,
    }
}

#[derive(Debug, Deserialize)]
struct EventRule {
    anchor_sb_day_of_epoch: i64,
    interval_sb_days: i64,
    duration_sb_days: f64,
}

/// The rule's next occurrence as of `now` -- if the event is currently
/// ongoing, returns *this* occurrence's start/end (not the following one),
/// so an in-progress event doesn't disappear from the list.
fn next_occurrence(rule: &EventRule, now: i64) -> (i64, i64) {
    let interval_secs = rule.interval_sb_days as f64 * SB_DAY_SECONDS;
    let anchor_secs = SKYBLOCK_EPOCH_UNIX as f64 + rule.anchor_sb_day_of_epoch as f64 * SB_DAY_SECONDS;
    let duration_secs = rule.duration_sb_days * SB_DAY_SECONDS;

    let elapsed = now as f64 - anchor_secs;
    let cycles = (elapsed / interval_secs).floor();
    let mut start = anchor_secs + cycles * interval_secs;
    if (now as f64) >= start + duration_secs {
        start += interval_secs;
    }
    (start.round() as i64, (start + duration_secs).round() as i64)
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct CalendarEvent {
    pub id: String,
    pub name: String,
    pub starts_at: f64,
    pub ends_at: f64,
    pub notify_lead_secs: i32,
    pub enabled: bool,
    pub verified_at: Option<f64>,
    /// `verified_at.is_none()` -- surfaced as its own field so the frontend
    /// never has to re-derive "is this provisional" from a timestamp,
    /// matching `ForgeRecipe::duration_verified`'s convention.
    pub provisional: bool,
    /// Short, plain-language caveat shown directly next to the event name
    /// when its modeled window differs from what a player would
    /// intuitively expect (e.g. Mayor Election covers the whole open-voting
    /// window, not just the close). `None` for the ordinary case.
    pub ui_note: Option<String>,
    pub data_age_seconds: i32,
}

/// Every enabled event whose next occurrence starts within `within_hours`
/// from now, plus any event currently in progress (regardless of
/// `within_hours`) -- an ongoing Mayor Election shouldn't vanish from the
/// list just because it started outside the lookahead window.
pub fn list_upcoming_events(
    conn: &Connection,
    within_hours: i32,
) -> Result<Vec<CalendarEvent>, CalendarError> {
    let now = now_unix();
    let horizon = now + (within_hours as i64) * 3600;

    let rows = queries::all_calendar_events(conn)?;
    let mut events = Vec::with_capacity(rows.len());
    for row in rows {
        if !row.enabled {
            continue;
        }
        let rule: EventRule = serde_json::from_str(&row.rule_json)?;
        let (starts_at, ends_at) = next_occurrence(&rule, now);
        let ongoing = starts_at <= now && now < ends_at;
        if !ongoing && starts_at > horizon {
            continue;
        }
        events.push(CalendarEvent {
            id: row.id,
            name: row.name,
            starts_at: starts_at as f64,
            ends_at: ends_at as f64,
            notify_lead_secs: row.notify_lead_secs,
            enabled: row.enabled,
            verified_at: row.verified_at.map(|v| v as f64),
            provisional: row.verified_at.is_none(),
            ui_note: row.ui_note,
            data_age_seconds: 0,
        });
    }
    events.sort_by(|a, b| a.starts_at.partial_cmp(&b.starts_at).unwrap());
    Ok(events)
}

/// Every configured event regardless of `enabled` -- `list_upcoming_events`
/// deliberately hides disabled rules (it backs both the notification sweep
/// and general "what's coming" display, where a disabled event should be
/// invisible), which would make a disabled event's toggle impossible to
/// find again. This is what the settings/timers panel's event list uses
/// instead, so the user can always re-enable something they turned off.
pub fn list_all_events(conn: &Connection) -> Result<Vec<CalendarEvent>, CalendarError> {
    let now = now_unix();
    let rows = queries::all_calendar_events(conn)?;
    let mut events = Vec::with_capacity(rows.len());
    for row in rows {
        let rule: EventRule = serde_json::from_str(&row.rule_json)?;
        let (starts_at, ends_at) = next_occurrence(&rule, now);
        events.push(CalendarEvent {
            id: row.id,
            name: row.name,
            starts_at: starts_at as f64,
            ends_at: ends_at as f64,
            notify_lead_secs: row.notify_lead_secs,
            enabled: row.enabled,
            verified_at: row.verified_at.map(|v| v as f64),
            provisional: row.verified_at.is_none(),
            ui_note: row.ui_note,
            data_age_seconds: 0,
        });
    }
    events.sort_by(|a, b| a.starts_at.partial_cmp(&b.starts_at).unwrap());
    Ok(events)
}

pub fn set_calendar_event_enabled(
    conn: &Connection,
    id: &str,
    enabled: bool,
) -> Result<(), CalendarError> {
    queries::set_calendar_event_enabled(conn, id, enabled)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_moment_is_early_spring_year_1_midnight() {
        // Can't call get_skyblock_time() (reads the real clock) -- exercise
        // the same math directly at exactly the epoch.
        let elapsed_secs = 0.0_f64;
        let sb_day_of_epoch = (elapsed_secs / SB_DAY_SECONDS).floor() as i64;
        assert_eq!(sb_day_of_epoch, 0);
        let year = sb_day_of_epoch.div_euclid(SB_DAYS_PER_YEAR) + 1;
        let day_in_year = sb_day_of_epoch.rem_euclid(SB_DAYS_PER_YEAR);
        assert_eq!(year, 1);
        assert_eq!(day_in_year / SB_DAYS_PER_MONTH, 0); // Early Spring
        assert_eq!(day_in_year % SB_DAYS_PER_MONTH + 1, 1); // day 1
    }

    #[test]
    fn one_sb_year_after_epoch_is_year_2_day_1() {
        let elapsed_secs = SB_DAYS_PER_YEAR as f64 * SB_DAY_SECONDS;
        let sb_day_of_epoch = (elapsed_secs / SB_DAY_SECONDS).floor() as i64;
        let year = sb_day_of_epoch.div_euclid(SB_DAYS_PER_YEAR) + 1;
        let day_in_year = sb_day_of_epoch.rem_euclid(SB_DAYS_PER_YEAR);
        assert_eq!(year, 2);
        assert_eq!(day_in_year, 0);
    }

    #[test]
    fn dark_auction_next_occurrence_is_hourly_from_epoch() {
        let rule = EventRule {
            anchor_sb_day_of_epoch: 0,
            interval_sb_days: 3,
            duration_sb_days: 0.0,
        };
        // 90 minutes after the epoch: one Dark Auction (at +60m) has already
        // passed, so the next one is at +120m.
        let now = SKYBLOCK_EPOCH_UNIX + 90 * 60;
        let (start, end) = next_occurrence(&rule, now);
        assert_eq!(start, SKYBLOCK_EPOCH_UNIX + 120 * 60);
        assert_eq!(end, start); // instantaneous event
    }

    #[test]
    fn ongoing_event_returns_its_own_window_not_the_next_one() {
        let rule = EventRule {
            anchor_sb_day_of_epoch: 1,
            interval_sb_days: 3,
            duration_sb_days: 1.0, // Jacob's contest: starts 1 SB day after epoch, lasts 1 SB day
        };
        let start_time = SKYBLOCK_EPOCH_UNIX + (1.0 * SB_DAY_SECONDS) as i64;
        let mid_event = start_time + 100; // still inside the 20-real-minute window
        let (start, end) = next_occurrence(&rule, mid_event);
        assert_eq!(start, start_time);
        assert_eq!(end, start_time + SB_DAY_SECONDS as i64);
    }

    #[test]
    fn list_upcoming_events_seeds_and_filters_by_horizon() {
        let mut conn = crate::db::open_test_db();
        crate::ingest::calendar::seed(&mut conn).unwrap();
        // A generous window should return at least the Dark Auction, which
        // recurs every real-life hour.
        let events = list_upcoming_events(&conn, 2).unwrap();
        assert!(events.iter().any(|e| e.id == "dark_auction"));
        // Sorted ascending by start time.
        for w in events.windows(2) {
            assert!(w[0].starts_at <= w[1].starts_at);
        }
    }
}
