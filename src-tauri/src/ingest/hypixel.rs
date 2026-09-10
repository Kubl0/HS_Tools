use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde::Deserialize;
use tauri::{AppHandle, Manager};
use thiserror::Error;

use crate::db::{now_unix, queries, Db};
use crate::ingest::neu_repo::{extract_tier, strip_color_codes};
use crate::ingest::HypixelClient;

const BAZAAR_URL: &str = "https://api.hypixel.net/v2/skyblock/bazaar";
const POLL_INTERVAL: Duration = Duration::from_secs(60);

const AUCTIONS_ENDED_URL: &str = "https://api.hypixel.net/v2/skyblock/auctions_ended";
const AUCTIONS_ENDED_POLL_INTERVAL: Duration = Duration::from_secs(60);

const AUCTIONS_URL: &str = "https://api.hypixel.net/v2/skyblock/auctions";
const AUCTIONS_SWEEP_INTERVAL: Duration = Duration::from_secs(5 * 60);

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

// --- item identity decode (narrow, pulled forward from M4b) --------------
//
// `auctions_ended` never exposes `item_id`/`item_name`/`tier` as plain JSON,
// only `item_bytes` (base64 + gzip + NBT). Neither does `auctions` expose
// SkyBlock's internal item id — only the display name/tier/category, which
// is enough for the sweep but not for keying rows the way `items.id` does.
// This function decodes just enough of `item_bytes` to identify a row:
// `ExtraAttributes.id`, stack `Count`, and a raw (uninterpreted) dump of
// `ExtraAttributes` for `attributes_json`. It does not know about modifier
// percentages, reforges, or valuation — that is still all M4b's job, built
// on top of this rather than re-deriving it. See docs/SPEC.md §8 M2a note.

#[derive(Debug, Default, Clone)]
pub(crate) struct ItemIdentity {
    pub item_id: Option<String>,
    /// `None` only when the NBT itself couldn't be decoded at all — not to be
    /// confused with a decoded stack whose `Count` tag was merely absent
    /// (that legitimately defaults to 1, see `default_count`). `0` is a real
    /// value this could take if ever misused as "unknown"; never coerce a
    /// decode failure to it.
    pub count: Option<i32>,
    pub item_name: Option<String>,
    pub tier: Option<String>,
    pub attributes_json: Option<String>,
}

#[derive(Deserialize)]
struct ItemBytesRoot {
    #[serde(default)]
    i: Vec<NbtItemStack>,
}

#[derive(Deserialize)]
struct NbtItemStack {
    #[serde(rename = "Count", default = "default_count")]
    count: i8,
    tag: Option<NbtItemTag>,
}

fn default_count() -> i8 {
    1
}

#[derive(Deserialize)]
struct NbtItemTag {
    #[serde(rename = "ExtraAttributes", default)]
    extra_attributes: Option<HashMap<String, fastnbt::Value>>,
    display: Option<NbtDisplay>,
}

#[derive(Deserialize)]
struct NbtDisplay {
    #[serde(rename = "Name")]
    name: Option<String>,
    #[serde(rename = "Lore", default)]
    lore: Vec<String>,
}

fn decode_item_bytes(b64: &str) -> Option<Vec<u8>> {
    let compressed = BASE64.decode(b64).ok()?;
    let mut decoder = flate2::read::GzDecoder::new(&compressed[..]);
    let mut buf = Vec::new();
    decoder.read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// Tolerant by design (see CLAUDE.md "Data safety"): any decode failure at
/// any step just yields an empty identity rather than failing the whole
/// poll. A row with `item_id: None` is inspectable and excluded from
/// per-item lookups; it is never silently mislabeled.
pub(crate) fn extract_item_identity(item_bytes_b64: &str) -> ItemIdentity {
    let Some(raw) = decode_item_bytes(item_bytes_b64) else {
        return ItemIdentity::default();
    };
    let Ok(root) = fastnbt::from_bytes::<ItemBytesRoot>(&raw) else {
        return ItemIdentity::default();
    };
    let Some(item) = root.i.into_iter().next() else {
        return ItemIdentity::default();
    };

    let count = Some(item.count.max(1) as i32);
    let extra = item.tag.as_ref().and_then(|t| t.extra_attributes.clone());

    let item_id = extra
        .as_ref()
        .and_then(|m| m.get("id"))
        .and_then(|v| match v {
            fastnbt::Value::String(s) => Some(s.clone()),
            _ => None,
        });
    let attributes_json = extra.as_ref().and_then(|m| serde_json::to_string(m).ok());

    let display = item.tag.and_then(|t| t.display);
    let item_name = display
        .as_ref()
        .and_then(|d| d.name.as_deref())
        .map(strip_color_codes);
    let tier = display.as_ref().and_then(|d| extract_tier(&d.lore));

    ItemIdentity {
        item_id,
        count,
        item_name,
        tier,
        attributes_json,
    }
}

// --- auctions_ended poller (M2a) ------------------------------------------

#[derive(Deserialize)]
struct AuctionsEndedResponse {
    success: bool,
    auctions: Vec<EndedAuction>,
}

#[derive(Deserialize)]
struct EndedAuction {
    auction_id: String,
    timestamp: i64,
    price: f64,
    #[serde(default)]
    bin: bool,
    item_bytes: String,
}

/// `auctions_ended` is a rolling 60s window of completed sales (docs/SPEC.md
/// §3.1) — missing a poll loses that window permanently, so this polls at
/// the same cadence as the window itself and appends every result.
pub fn spawn_auctions_ended_poller(app: AppHandle, client: Arc<HypixelClient>) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(AUCTIONS_ENDED_POLL_INTERVAL);
        loop {
            interval.tick().await;
            if let Err(e) = poll_auctions_ended_once(&app, &client).await {
                tracing::warn!(error = %e, "auctions_ended poll failed");
            }
        }
    });
}

async fn poll_auctions_ended_once(
    app: &AppHandle,
    client: &HypixelClient,
) -> Result<(), PollError> {
    client.limiter.until_ready().await;

    let body: AuctionsEndedResponse = client
        .http
        .get(AUCTIONS_ENDED_URL)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    if !body.success {
        return Err(PollError::ApiFailure);
    }

    let rows: Vec<queries::AuctionSaleRow> = body
        .auctions
        .into_iter()
        .map(|a| {
            let identity = extract_item_identity(&a.item_bytes);
            queries::AuctionSaleRow {
                uuid: a.auction_id,
                item_id: identity.item_id,
                ts: a.timestamp / 1000,
                price: a.price,
                bin: a.bin,
                count: identity.count,
                item_name: identity.item_name,
                tier: identity.tier,
                attributes_json: identity.attributes_json,
            }
        })
        .collect();
    let count = rows.len();

    let db = app.state::<Db>();
    let mut conn = db.0.lock().expect("db mutex poisoned");
    queries::insert_auction_sales(&mut conn, &rows)?;

    tracing::info!(sales = count, "auctions_ended snapshot recorded");
    Ok(())
}

// --- full auctions sweep (M2a) --------------------------------------------

#[derive(Deserialize)]
struct AuctionsPageResponse {
    success: bool,
    #[serde(rename = "totalPages")]
    total_pages: i32,
    #[serde(rename = "lastUpdated")]
    last_updated: i64,
    auctions: Vec<AuctionEntry>,
}

#[derive(Deserialize)]
struct AuctionEntry {
    uuid: String,
    item_name: String,
    end: i64,
    starting_bid: f64,
    item_bytes: String,
    #[serde(default)]
    bin: bool,
}

/// Full sweep of `/skyblock/auctions`, every 5 minutes per docs/SPEC.md §3.1.
/// Pages are walked sequentially through the shared rate limiter (the
/// endpoint requires this — see §9 "Auction sweep cost"), and the sweep is
/// skipped entirely when `lastUpdated` hasn't moved since the last one.
pub fn spawn_auctions_sweep(app: AppHandle, client: Arc<HypixelClient>) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(AUCTIONS_SWEEP_INTERVAL);
        loop {
            interval.tick().await;
            if let Err(e) = sweep_auctions_once(&app, &client).await {
                tracing::warn!(error = %e, "auctions sweep failed");
            }
        }
    });
}

async fn fetch_auctions_page(
    client: &HypixelClient,
    page: i32,
) -> Result<AuctionsPageResponse, PollError> {
    client.limiter.until_ready().await;
    let body: AuctionsPageResponse = client
        .http
        .get(AUCTIONS_URL)
        .query(&[("page", page)])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    if !body.success {
        return Err(PollError::ApiFailure);
    }
    Ok(body)
}

fn collect_bin_rows(auctions: &[AuctionEntry], out: &mut Vec<queries::ActiveBinRow>) {
    for a in auctions {
        if !a.bin {
            continue;
        }
        let identity = extract_item_identity(&a.item_bytes);
        out.push(queries::ActiveBinRow {
            uuid: a.uuid.clone(),
            item_id: identity.item_id,
            price: a.starting_bid,
            count: identity.count,
            ends_at: a.end / 1000,
            item_name: Some(a.item_name.clone()),
            attributes_json: identity.attributes_json,
        });
    }
}

async fn sweep_auctions_once(app: &AppHandle, client: &HypixelClient) -> Result<(), PollError> {
    let page0 = fetch_auctions_page(client, 0).await?;

    let last_swept: Option<i64> = {
        let db = app.state::<Db>();
        let conn = db.0.lock().expect("db mutex poisoned");
        queries::get_meta(&conn, queries::LAST_AUCTIONS_SWEEP_LASTUPDATED_KEY)?
            .and_then(|s| s.parse().ok())
    };
    if last_swept == Some(page0.last_updated) {
        tracing::debug!(
            last_updated = page0.last_updated,
            "auctions sweep skipped, unchanged"
        );
        return Ok(());
    }

    let total_pages = page0.total_pages.max(1);
    let mut bins: Vec<queries::ActiveBinRow> = Vec::new();
    collect_bin_rows(&page0.auctions, &mut bins);

    for page in 1..total_pages {
        let resp = fetch_auctions_page(client, page).await?;
        collect_bin_rows(&resp.auctions, &mut bins);
    }

    let swept_at = now_unix();
    let count = bins.len();

    let db = app.state::<Db>();
    let mut conn = db.0.lock().expect("db mutex poisoned");
    queries::replace_active_bins(&mut conn, &bins, swept_at)?;
    queries::set_meta(
        &conn,
        queries::LAST_AUCTIONS_SWEEP_LASTUPDATED_KEY,
        &page0.last_updated.to_string(),
    )?;

    tracing::info!(bins = count, pages = total_pages, "auctions sweep complete");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Round-trips a synthetic item through the same encode Hypixel uses
    /// (gzip + NBT list-of-compounds under root tag "i") so a regression in
    /// `extract_item_identity` fails loudly instead of silently nulling
    /// every `item_id` in production.
    #[test]
    fn extract_item_identity_decodes_synthetic_item() {
        use flate2::write::GzEncoder;
        use flate2::Compression;
        use std::io::Write;

        let mut extra_attributes = HashMap::new();
        extra_attributes.insert(
            "id".to_string(),
            fastnbt::Value::String("HYPERION".to_string()),
        );
        extra_attributes.insert("hot_potato_count".to_string(), fastnbt::Value::Byte(10));

        #[derive(serde::Serialize)]
        struct Root {
            i: Vec<Stack>,
        }
        #[derive(serde::Serialize)]
        struct Stack {
            #[serde(rename = "Count")]
            count: i8,
            tag: Tag,
        }
        #[derive(serde::Serialize)]
        struct Tag {
            #[serde(rename = "ExtraAttributes")]
            extra_attributes: HashMap<String, fastnbt::Value>,
            display: Display,
        }
        #[derive(serde::Serialize)]
        struct Display {
            #[serde(rename = "Name")]
            name: String,
            #[serde(rename = "Lore")]
            lore: Vec<String>,
        }

        let root = Root {
            i: vec![Stack {
                count: 1,
                tag: Tag {
                    extra_attributes,
                    display: Display {
                        name: "\u{a7}6Hyperion".to_string(),
                        lore: vec!["\u{a7}6\u{a7}lLEGENDARY SWORD".to_string()],
                    },
                },
            }],
        };

        let nbt_bytes = fastnbt::to_bytes(&root).expect("encode synthetic nbt");
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&nbt_bytes).expect("gzip synthetic nbt");
        let gzipped = encoder.finish().expect("finish gzip");
        let b64 = BASE64.encode(gzipped);

        let identity = extract_item_identity(&b64);

        assert_eq!(identity.item_id.as_deref(), Some("HYPERION"));
        assert_eq!(identity.count, Some(1));
        assert_eq!(identity.item_name.as_deref(), Some("Hyperion"));
        assert_eq!(identity.tier.as_deref(), Some("LEGENDARY"));
        assert!(identity
            .attributes_json
            .as_deref()
            .unwrap_or_default()
            .contains("HYPERION"));
    }

    #[test]
    fn extract_item_identity_tolerates_garbage() {
        let identity = extract_item_identity("not valid base64 nbt at all");
        assert_eq!(identity.item_id, None);
        assert_eq!(identity.count, None);
    }
}
