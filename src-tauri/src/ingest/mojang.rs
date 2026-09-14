//! Mojang username -> UUID resolution (docs/SPEC.md §8 M4a).
//!
//! Keyless (no Hypixel API key involved) and on-demand only -- there is no
//! poller here. `services::profile` calls `resolve` directly the same way
//! `services::wiki` calls `ingest::wiki` (see that module's doc comment):
//! this is the only code that touches `api.mojang.com`, and the caller owns
//! the cache-or-fetch decision and the DB write.
//!
//! Verified live against the real, current Mojang API during development
//! (no key or auth required for this endpoint):
//! - A known real account (`Notch`) returns `200` with `{"id": "<32-hex,
//!   no dashes>", "name": "Notch"}`.
//! - A syntactically invalid name (too long) returns `400`.
//! - A well-formed but non-existent name returns `404` with an
//!   `errorMessage` body.
//!
//! Both non-success cases are handled explicitly below rather than assumed.

use serde::Deserialize;
use thiserror::Error;

use crate::ingest::USER_AGENT;

const MOJANG_LOOKUP_URL: &str = "https://api.mojang.com/users/profiles/minecraft/";

#[derive(Debug, Error)]
pub enum MojangError {
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("no Mojang account with that username")]
    NotFound,
}

#[derive(Debug, Deserialize)]
struct MojangProfileResponse {
    id: String,
    name: String,
}

#[derive(Debug, Clone)]
pub struct MojangProfile {
    /// Dashed UUID (`8-4-4-4-12`), matching the shape used everywhere else
    /// in this app (Hypixel's own API also expects/returns dashed UUIDs).
    pub uuid: String,
    /// Canonical current casing, as Mojang has it on file today -- not
    /// necessarily what the caller typed.
    pub ign: String,
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .build()
        .expect("failed to build reqwest client")
}

fn insert_dashes(raw_uuid: &str) -> String {
    if raw_uuid.len() != 32 {
        // Not the shape we expect; return as-is rather than panicking on a
        // slice index. Tolerant parsing per CLAUDE.md "Data safety" -- a
        // malformed id here just means the caller gets an unusable id back,
        // not a crash.
        return raw_uuid.to_string();
    }
    format!(
        "{}-{}-{}-{}-{}",
        &raw_uuid[0..8],
        &raw_uuid[8..12],
        &raw_uuid[12..16],
        &raw_uuid[16..20],
        &raw_uuid[20..32]
    )
}

/// One-shot lookup, no rate limiter -- this is a user-triggered, on-demand
/// call (never polled). Mojang's endpoint is unauthenticated and has no
/// documented per-request limit anywhere near what a single interactive
/// lookup could hit.
///
/// `Err(MojangError::NotFound)` covers both a genuinely unknown username
/// (`404`) and a syntactically invalid one (`400`, e.g. too long or
/// containing characters no Minecraft username can have) -- both mean the
/// same thing to a caller: "not a resolvable account," not a transport
/// failure.
pub async fn resolve(ign: &str) -> Result<MojangProfile, MojangError> {
    let resp = http_client()
        .get(format!("{MOJANG_LOOKUP_URL}{ign}"))
        .send()
        .await?;

    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::BAD_REQUEST {
        return Err(MojangError::NotFound);
    }

    let body: MojangProfileResponse = resp.error_for_status()?.json().await?;
    Ok(MojangProfile {
        uuid: insert_dashes(&body.id),
        ign: body.name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_dashes_formats_a_32_char_hex_id() {
        let raw = "0123456789abcdef0123456789abcdef";
        assert_eq!(raw.len(), 32);
        assert_eq!(insert_dashes(raw), "01234567-89ab-cdef-0123-456789abcdef");
    }

    #[test]
    fn insert_dashes_tolerates_wrong_length() {
        assert_eq!(insert_dashes("not-a-uuid"), "not-a-uuid");
    }
}
