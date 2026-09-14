pub mod calendar;
pub(crate) mod forge;
pub mod hypixel;
pub mod icons;
pub mod mojang;
pub mod neu_repo;
pub mod profile;
pub mod rollup;
pub mod timers;
pub mod wiki;

use std::num::NonZeroU32;
use std::sync::Arc;

use governor::clock::DefaultClock;
use governor::state::{InMemoryState, NotKeyed};
use governor::{Quota, RateLimiter};
use tauri::{AppHandle, Manager};

/// Shared across every outbound request this app makes, not just Hypixel's
/// — `icons.rs`'s `textures.minecraft.net` fetches reuse this too.
pub(crate) const USER_AGENT: &str = "sbc/0.1 (+github.com/Kubl0/HS_Tools)";

pub type HypixelRateLimiter = RateLimiter<NotKeyed, InMemoryState, DefaultClock>;

/// Shared HTTP client + rate limiter for every `api.hypixel.net` call.
/// One limiter instance is reused across every poller (bazaar, auctions,
/// auctions_ended) so they never collectively exceed the budget.
pub struct HypixelClient {
    pub http: reqwest::Client,
    pub limiter: HypixelRateLimiter,
}

impl HypixelClient {
    fn new() -> Self {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .build()
            .expect("failed to build reqwest client");
        // Keyless endpoints publish no documented rate limit; 2 req/s with a
        // burst of 4 is comfortably under anything Hypixel would object to
        // for a single desktop client.
        let quota =
            Quota::per_second(NonZeroU32::new(2).unwrap()).allow_burst(NonZeroU32::new(4).unwrap());
        Self {
            http,
            limiter: RateLimiter::direct(quota),
        }
    }
}

/// Starts every background job: the bazaar poller, the auctions_ended
/// poller, the full auctions sweep, the NEU-REPO sync loop, the nightly
/// candle rollup + prune, and the timer/calendar-event notification sweep.
/// Called once from `setup()`.
pub fn spawn_all(app: AppHandle) {
    app.manage(timers::NotifiedEvents::default());

    let hypixel = Arc::new(HypixelClient::new());
    hypixel::spawn_bazaar_poller(app.clone(), hypixel.clone());
    hypixel::spawn_auctions_ended_poller(app.clone(), hypixel.clone());
    hypixel::spawn_auctions_sweep(app.clone(), hypixel.clone());
    neu_repo::spawn_sync_loop(app.clone());
    rollup::spawn_nightly_job(app.clone());
    timers::spawn_sweep(app);
}
