//! Timer + calendar-event notification sweep (docs/SPEC.md §8 M3c).
//!
//! Polls every 15s and fires an OS notification for:
//! - any active timer whose `target_at` has passed (repeating timers are
//!   rearmed for their next cycle; one-shot timers are deactivated) --
//!   `target_at` is the only thing read, never elapsed process time, so a
//!   timer set before the app was closed still fires correctly on the next
//!   sweep after relaunch;
//! - any enabled calendar event entering its configurable notify-lead
//!   window before it starts.
//!
//! Calendar-event notifications are deduplicated by `(event id, occurrence
//! start)` in an in-memory set, not a DB column -- simpler than a schema
//! change, at the cost of one possible duplicate notification if the app
//! restarts inside an event's lead window. Acceptable: a timer missing its
//! notification would be a real bug (nothing else tells the user), but a
//! calendar event notifying twice around a restart is just noise.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;
use tauri_specta::Event;

use crate::db::{now_unix, queries, Db};
use crate::services::calendar;

const SWEEP_INTERVAL: Duration = Duration::from_secs(15);

/// Payload for the `timer-notification` event (docs/POST_M4_FIXES.md §3).
/// The frontend listens for this to drive the sound + in-app toast that
/// accompany the OS notification `notify()` already shows below -- one
/// firing point for all three, so the toast/sound automatically respect
/// the same `notify_lead_secs`/per-timer `notify` gating the OS
/// notification already does, with no separate logic to keep in sync.
#[derive(Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct TimerNotification {
    pub title: String,
    pub body: String,
}

/// Dedup set for calendar-event lead-time notifications, `app.manage`d
/// alongside `Db` -- see the module-level note on why this lives in memory
/// rather than a DB column.
#[derive(Default)]
pub struct NotifiedEvents(Mutex<HashSet<(String, i64)>>);

fn notify(app: &AppHandle, title: &str, body: &str) {
    if let Err(e) = app.notification().builder().title(title).body(body).show() {
        tracing::warn!(error = %e, title, "failed to show notification");
    }
    let event = TimerNotification {
        title: title.to_string(),
        body: body.to_string(),
    };
    if let Err(e) = event.emit(app) {
        tracing::warn!(error = %e, title, "failed to emit timer-notification event");
    }
}

fn sweep_timers(app: &AppHandle, conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    let now = now_unix();
    for row in queries::list_active_timers(conn)? {
        // Already fired and waiting on the user -- never re-notify or
        // auto-reschedule/deactivate on its behalf (docs/POST_M4_FIXES.md
        // follow-up: timers now require manual dismissal). `dismiss_timer`
        // is the only thing that clears `fired_at`.
        if row.fired_at.is_some() || row.target_at > now {
            continue;
        }
        if row.notify {
            notify(app, "Timer done", &row.label);
        }
        queries::mark_timer_fired(conn, row.id, now)?;
    }
    Ok(())
}

fn sweep_calendar_events(app: &AppHandle, conn: &rusqlite::Connection) {
    let already_notified = &app.state::<NotifiedEvents>().0;
    // A wide-ish lookahead so events with a long `notify_lead_secs` (the
    // Mayor Election notifies an hour ahead) are still seen well before
    // their window opens.
    let events = match calendar::list_upcoming_events(conn, 6) {
        Ok(events) => events,
        Err(e) => {
            tracing::warn!(error = %e, "failed to list upcoming calendar events");
            return;
        }
    };

    let now = now_unix() as f64;
    let mut seen = already_notified
        .lock()
        .expect("notified-set mutex poisoned");
    for event in events {
        let lead_secs = event.notify_lead_secs as f64;
        if event.starts_at - lead_secs > now {
            continue; // not inside its lead window yet
        }
        if event.starts_at < now {
            continue; // already started -- the lead-time notification's moment has passed
        }
        let key = (event.id.clone(), event.starts_at as i64);
        if seen.contains(&key) {
            continue;
        }
        notify(app, "Upcoming SkyBlock event", &event.name);
        seen.insert(key);
    }
    // Bound the set's growth -- keep only keys still relevant (naive but
    // sufficient: a handful of events, so this is at most a few hundred
    // entries per day).
    seen.retain(|(_, starts_at)| *starts_at as f64 > now - 3600.0);
}

pub fn spawn_sweep(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(SWEEP_INTERVAL);
        loop {
            interval.tick().await;
            let db = app.state::<Db>();
            let conn = db.0.lock().expect("db mutex poisoned");
            if let Err(e) = sweep_timers(&app, &conn) {
                tracing::warn!(error = %e, "timer sweep failed");
            }
            sweep_calendar_events(&app, &conn);
        }
    });
}
