pub mod queries;

use rusqlite::Connection;
use std::path::Path;
use std::sync::Mutex;

pub struct Db(pub Mutex<Connection>);

/// Unix timestamp in seconds. All `ts`/`bucket` columns store this.
pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock before unix epoch")
        .as_secs() as i64
}

/// Append-only, in order. Never edit a migration once it has shipped —
/// add a new one instead. Applied in order, tracked via `PRAGMA user_version`.
const MIGRATIONS: &[(&str, &str)] = &[
    ("0001_init", include_str!("migrations/0001_init.sql")),
    ("0002_bazaar", include_str!("migrations/0002_bazaar.sql")),
    (
        "0003_auctions",
        include_str!("migrations/0003_auctions.sql"),
    ),
    ("0004_recipes", include_str!("migrations/0004_recipes.sql")),
    (
        "0005_item_icons",
        include_str!("migrations/0005_item_icons.sql"),
    ),
    (
        "0006_recipes_rebuild",
        include_str!("migrations/0006_recipes_rebuild.sql"),
    ),
    (
        "0007_forge_recipes",
        include_str!("migrations/0007_forge_recipes.sql"),
    ),
    (
        "0008_wiki_cache",
        include_str!("migrations/0008_wiki_cache.sql"),
    ),
    (
        "0009_wiki_cache_source_date",
        include_str!("migrations/0009_wiki_cache_source_date.sql"),
    ),
    (
        "0010_timers_calendar",
        include_str!("migrations/0010_timers_calendar.sql"),
    ),
    (
        "0011_calendar_event_ui_note",
        include_str!("migrations/0011_calendar_event_ui_note.sql"),
    ),
    (
        "0012_profiles",
        include_str!("migrations/0012_profiles.sql"),
    ),
    (
        "0013_item_valuations",
        include_str!("migrations/0013_item_valuations.sql"),
    ),
    (
        "0014_timer_fired_at",
        include_str!("migrations/0014_timer_fired_at.sql"),
    ),
    (
        "0015_chat_history",
        include_str!("migrations/0015_chat_history.sql"),
    ),
];

pub fn init(db_path: &Path) -> rusqlite::Result<Db> {
    let conn = Connection::open(db_path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    run_migrations(&conn)?;
    Ok(Db(Mutex::new(conn)))
}

/// In-memory, fully-migrated connection for service-layer unit tests.
#[cfg(test)]
pub(crate) fn open_test_db() -> Connection {
    let conn = Connection::open_in_memory().expect("open in-memory sqlite");
    run_migrations(&conn).expect("run migrations on test db");
    conn
}

fn run_migrations(conn: &Connection) -> rusqlite::Result<()> {
    let current_version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let current_version = current_version as usize;

    for (i, (name, sql)) in MIGRATIONS.iter().enumerate() {
        let version = i + 1;
        if version <= current_version {
            continue;
        }
        conn.execute_batch(sql)?;
        conn.pragma_update(None, "user_version", version as i64)?;
        tracing::info!(migration = name, version, "applied migration");
    }

    Ok(())
}
