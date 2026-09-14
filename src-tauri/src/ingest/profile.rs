//! Hypixel `/v2/skyblock/profiles` fetch (docs/SPEC.md §3.1, §8 M4a).
//!
//! Keyed and on-demand only -- there is no poller here, unlike
//! `ingest::hypixel`'s bazaar/auctions pollers. `services::profile` decides
//! when to call `fetch_profiles` (cache miss or the 10-minute TTL expired)
//! the same way `services::wiki` decides when to call `ingest::wiki` — see
//! that module's doc comment for why this deviates from the usual
//! ingest -> db -> services poller flow.
//!
//! **Not yet exercised against a live response.** Building this required no
//! Hypixel API key (a 31-day account-age requirement on generating one from
//! the Developer Dashboard hadn't cleared yet as of this writing — see
//! docs/SPEC.md §10), so the deserialization shapes below are best-effort
//! from public documentation and long-stable community convention, not
//! confirmed against a real payload. The top-level envelope
//! (`success`/`profiles[]`/`profile_id`/`cute_name`/`game_mode`/`selected`/
//! `members` keys) is the part most likely to be exactly right — that shape
//! has been stable and widely documented for years. The *member* object's
//! internal sections (skills/slayer/dungeons/mining_core/collection) are
//! the risky part; see `services::profile`'s doc comment for how those are
//! handled defensively. Cross-check this whole module against a real fetch
//! the first time a key becomes available, before trusting any parsed
//! section as fact.

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

use crate::ingest::USER_AGENT;

const PROFILES_URL: &str = "https://api.hypixel.net/v2/skyblock/profiles";

#[derive(Debug, Error)]
pub enum ProfileFetchError {
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("hypixel api reported success=false: {0:?}")]
    ApiFailure(Option<String>),
    #[error("invalid or missing hypixel api key")]
    InvalidKey,
    #[error("rate limited by hypixel, retry later")]
    RateLimited,
}

#[derive(Debug, Deserialize)]
struct ProfilesResponse {
    success: bool,
    cause: Option<String>,
    #[serde(default)]
    profiles: Option<Vec<RawProfile>>,
}

#[derive(Debug, Deserialize)]
pub struct RawProfile {
    pub profile_id: String,
    pub cute_name: Option<String>,
    pub game_mode: Option<String>,
    #[serde(default)]
    pub selected: bool,
    /// Raw, untyped per-member data — deliberately `serde_json::Value`
    /// rather than a strict struct. See this module's doc comment: the
    /// member shape isn't verified yet, so a wrong guess about one nested
    /// field must not fail deserialization of the whole profiles list.
    /// `services::profile` does the (best-effort, defensive) section
    /// extraction from this raw value.
    #[serde(default)]
    pub members: std::collections::HashMap<String, Value>,
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(20))
        .build()
        .expect("failed to build reqwest client")
}

/// Fetches every SkyBlock profile for a player UUID. Requires a Hypixel
/// Developer Dashboard API key (docs/SPEC.md §3.1) — sent as the `API-Key`
/// header, Hypixel's current documented convention for keyed v2 endpoints.
///
/// `Ok(vec![])` is a legitimate result (a real account with zero SkyBlock
/// profiles — never played SkyBlock). `success: false` with no HTTP error
/// status is mapped to specific error variants where the `cause` string is
/// recognizable (invalid key, throttled); anything else surfaces the raw
/// `cause` text via `ApiFailure` rather than a generic message.
pub async fn fetch_profiles(
    api_key: &str,
    player_uuid: &str,
) -> Result<Vec<RawProfile>, ProfileFetchError> {
    let resp = http_client()
        .get(PROFILES_URL)
        .header("API-Key", api_key)
        .query(&[("uuid", player_uuid)])
        .send()
        .await?;

    if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(ProfileFetchError::RateLimited);
    }
    if resp.status() == reqwest::StatusCode::FORBIDDEN
        || resp.status() == reqwest::StatusCode::UNAUTHORIZED
    {
        return Err(ProfileFetchError::InvalidKey);
    }

    let body: ProfilesResponse = resp.error_for_status()?.json().await?;
    if !body.success {
        let cause = body.cause.unwrap_or_default();
        if cause.to_lowercase().contains("key") {
            return Err(ProfileFetchError::InvalidKey);
        }
        if cause.to_lowercase().contains("throttl") || cause.to_lowercase().contains("rate") {
            return Err(ProfileFetchError::RateLimited);
        }
        return Err(ProfileFetchError::ApiFailure(Some(cause)));
    }

    Ok(body.profiles.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Guards the one part of the envelope this module is most confident
    /// about — see the module doc comment. A synthetic fixture proves the
    /// deserialization logic is internally consistent; it does NOT prove
    /// the fixture matches Hypixel's real response shape.
    #[test]
    fn parses_a_synthetic_success_envelope() {
        let json = serde_json::json!({
            "success": true,
            "profiles": [
                {
                    "profile_id": "abc123",
                    "cute_name": "Apple",
                    "game_mode": null,
                    "selected": true,
                    "members": {
                        "player-uuid": { "some_field": 1 }
                    }
                }
            ]
        });
        let body: ProfilesResponse = serde_json::from_value(json).unwrap();
        assert!(body.success);
        let profiles = body.profiles.unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].profile_id, "abc123");
        assert_eq!(profiles[0].cute_name.as_deref(), Some("Apple"));
        assert!(profiles[0].selected);
        assert!(profiles[0].members.contains_key("player-uuid"));
    }

    #[test]
    fn parses_a_synthetic_failure_envelope() {
        let json = serde_json::json!({ "success": false, "cause": "Invalid API key" });
        let body: ProfilesResponse = serde_json::from_value(json).unwrap();
        assert!(!body.success);
        assert_eq!(body.cause.as_deref(), Some("Invalid API key"));
    }
}
