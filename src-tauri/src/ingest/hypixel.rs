use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use tauri::{AppHandle, Manager};
use thiserror::Error;

use crate::db::{now_unix, queries, Db};
use crate::ingest::HypixelClient;

const BAZAAR_URL: &str = "https://api.hypixel.net/v2/skyblock/bazaar";
const POLL_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Error)]
enum PollError {
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("bazaar api reported success=false")]
    ApiFailure,
}

#[derive(Deserialize)]
struct BazaarResponse {
    success: bool,
    #[serde(rename = "lastUpdated")]
    last_updated: i64,
    products: HashMap<String, BazaarProduct>,
}

#[derive(Deserialize)]
struct BazaarProduct {
    quick_status: QuickStatus,
}

// `default` on every field is a deliberate tolerant-parsing tradeoff (see
// CLAUDE.md "Data safety"): if Hypixel ever omits one, it silently becomes
// 0 here rather than failing the whole poll — indistinguishable from a
// genuine 0. Hypixel's bazaar payload reliably includes all quick_status
// fields today, so this is a latent risk, not an active bug; revisit with
// Option<T> + explicit "field missing" handling if that ever changes.
#[derive(Deserialize)]
struct QuickStatus {
    #[serde(rename = "sellPrice", default)]
    sell_price: f64,
    #[serde(rename = "sellVolume", default)]
    sell_volume: i64,
    #[serde(rename = "sellMovingWeek", default)]
    sell_moving_week: i64,
    #[serde(rename = "sellOrders", default)]
    sell_orders: i64,
    #[serde(rename = "buyPrice", default)]
    buy_price: f64,
    #[serde(rename = "buyVolume", default)]
    buy_volume: i64,
    #[serde(rename = "buyMovingWeek", default)]
    buy_moving_week: i64,
    #[serde(rename = "buyOrders", default)]
    buy_orders: i64,
}

/// 60s bazaar poller, per docs/SPEC.md §3.1: the endpoint is Cloudflare-cached
/// and only refreshes server-side roughly every 60s, so polling faster just
/// wastes goodwill.
pub fn spawn_bazaar_poller(app: AppHandle, client: Arc<HypixelClient>) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(POLL_INTERVAL);
        loop {
            interval.tick().await;
            if let Err(e) = poll_once(&app, &client).await {
                tracing::warn!(error = %e, "bazaar poll failed");
            }
        }
    });
}

async fn poll_once(app: &AppHandle, client: &HypixelClient) -> Result<(), PollError> {
    client.limiter.until_ready().await;

    let body: BazaarResponse = client
        .http
        .get(BAZAAR_URL)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    if !body.success {
        return Err(PollError::ApiFailure);
    }

    let ts = body.last_updated / 1000;
    let rows: Vec<queries::BazaarSnapshotRow> = body
        .products
        .into_iter()
        .map(|(product_id, p)| queries::BazaarSnapshotRow {
            product_id,
            ts,
            buy_price: p.quick_status.buy_price,
            sell_price: p.quick_status.sell_price,
            buy_volume: p.quick_status.buy_volume,
            sell_volume: p.quick_status.sell_volume,
            buy_orders: p.quick_status.buy_orders,
            sell_orders: p.quick_status.sell_orders,
            buy_moving_week: p.quick_status.buy_moving_week,
            sell_moving_week: p.quick_status.sell_moving_week,
        })
        .collect();
    let count = rows.len();

    let db = app.state::<Db>();
    let mut conn = db.0.lock().expect("db mutex poisoned");
    queries::insert_bazaar_snapshots(&mut conn, &rows)?;
    queries::set_meta(
        &conn,
        queries::LAST_BAZAAR_SWEEP_KEY,
        &now_unix().to_string(),
    )?;

    tracing::info!(products = count, ts, "bazaar snapshot recorded");
    Ok(())
}
