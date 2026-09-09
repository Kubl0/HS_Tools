use std::time::Duration;

use tauri::{AppHandle, Manager};

use crate::db::{now_unix, queries, Db};

/// docs/SPEC.md §4 decision #3: raw snapshots kept 7 days, then rolled into
/// candles and pruned.
const RETENTION_SECS: i64 = 7 * 24 * 3600;
const JOB_INTERVAL: Duration = Duration::from_secs(24 * 3600);
const INTERVALS: &[(&str, i64)] = &[("5m", 300), ("1h", 3600), ("1d", 86400)];

/// Runs once at startup (so a long-closed app catches up immediately) and
/// then every 24h. Idempotent: safe to re-run over the same window.
pub fn spawn_nightly_job(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let app = app.clone();
            match tauri::async_runtime::spawn_blocking(move || run_once(&app)).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => tracing::warn!(error = %e, "bazaar rollup failed"),
                Err(e) => tracing::warn!(error = %e, "bazaar rollup task panicked"),
            }
            tokio::time::sleep(JOB_INTERVAL).await;
        }
    });
}

fn run_once(app: &AppHandle) -> rusqlite::Result<()> {
    let db = app.state::<Db>();
    let mut conn = db.0.lock().expect("db mutex poisoned");

    let now = now_unix();
    let cutoff = now - RETENTION_SECS;

    let checkpoint: i64 = queries::get_meta(&conn, queries::BAZAAR_ROLLUP_CHECKPOINT_KEY)?
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    // Reprocess a full extra largest-bucket-width of history so any bucket
    // that was only partially populated at the last checkpoint (its window
    // still open) gets recomputed from its true start, not just topped up.
    let largest_bucket = INTERVALS
        .iter()
        .map(|(_, secs)| *secs)
        .max()
        .unwrap_or(86400);
    let start_ts = (checkpoint - largest_bucket).max(0);

    let raw = queries::bazaar_snapshots_since(&conn, start_ts)?;

    for (label, bucket_secs) in INTERVALS {
        let candles = build_candles(&raw, *bucket_secs);
        queries::upsert_bazaar_candles(&mut conn, label, &candles)?;
    }

    let pruned = queries::prune_bazaar_snapshots(&conn, cutoff)?;
    queries::set_meta(
        &conn,
        queries::BAZAAR_ROLLUP_CHECKPOINT_KEY,
        &now.to_string(),
    )?;

    tracing::info!(
        raw_points = raw.len(),
        pruned,
        cutoff,
        "bazaar rollup + prune complete"
    );
    Ok(())
}

/// Single-pass OHLCV aggregation. `raw` must be sorted by (product_id, ts).
/// Price series is the buy/sell midpoint, since bazaar_candles stores one
/// series per product rather than separate buy/sell lines.
fn build_candles(raw: &[queries::RawSnapshotPoint], bucket_secs: i64) -> Vec<queries::CandleRow> {
    struct Acc {
        product_id: String,
        bucket: i64,
        open: f64,
        high: f64,
        low: f64,
        close: f64,
        vol_sum: i64,
        vol_count: i64,
    }

    let mut out = Vec::new();
    let mut current: Option<Acc> = None;

    for point in raw {
        let mid = (point.buy_price + point.sell_price) / 2.0;
        let bucket = (point.ts / bucket_secs) * bucket_secs;
        let vol = point.buy_volume + point.sell_volume;

        let same_bucket = current
            .as_ref()
            .is_some_and(|acc| acc.product_id == point.product_id && acc.bucket == bucket);

        if same_bucket {
            let acc = current.as_mut().unwrap();
            acc.high = acc.high.max(mid);
            acc.low = acc.low.min(mid);
            acc.close = mid;
            acc.vol_sum += vol;
            acc.vol_count += 1;
        } else {
            if let Some(acc) = current.take() {
                out.push(finish(acc));
            }
            current = Some(Acc {
                product_id: point.product_id.clone(),
                bucket,
                open: mid,
                high: mid,
                low: mid,
                close: mid,
                vol_sum: vol,
                vol_count: 1,
            });
        }
    }
    if let Some(acc) = current {
        out.push(finish(acc));
    }

    fn finish(acc: Acc) -> queries::CandleRow {
        queries::CandleRow {
            product_id: acc.product_id,
            bucket: acc.bucket,
            open: acc.open,
            high: acc.high,
            low: acc.low,
            close: acc.close,
            volume: acc.vol_sum / acc.vol_count.max(1),
        }
    }

    out
}
