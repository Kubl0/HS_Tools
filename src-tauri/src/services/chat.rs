//! AI chat conversation persistence (docs/SPEC.md §6, §8 M5 5c).
//!
//! Stores exactly the `ChatTurn` shapes `ai::provider`/`chatLoop.ts` already
//! use, one row per turn, verbatim as JSON -- the same "arbitrary JSON
//! crosses the boundary as a string" convention this codebase already uses
//! for `arguments_json`/`input_schema_json`/`attributes_json`, applied here
//! to SQLite storage rather than IPC. This module does not interpret turn
//! content at all; it's a thin ordered log, not a second copy of the chat
//! engine's logic.
//!
//! `hit_round_cap`/`number_flags_json` only ever apply to the *last* turn in
//! a call to `append_turns` -- by construction, that's always the
//! frontend-synthesized `Assistant { text: finalText, .. }` turn closing out
//! one user-message cycle (`chatLoop::runChatTurn` itself never pushes that
//! turn; the caller does, see `useChatSession.ts`). Every other turn in the
//! same call (the `User` turn, any tool-call/tool-result pairs) gets
//! `hit_round_cap = false` / `number_flags_json = None` unconditionally.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ai::provider::ChatTurn;
use crate::db::{now_unix, queries, Db};

#[derive(Debug, Error)]
pub enum ChatServiceError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("db mutex poisoned")]
    Poisoned,
    #[error("failed to serialize chat turn: {0}")]
    Serialize(#[from] serde_json::Error),
    #[error("no conversation with id {0}")]
    NotFound(i32),
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct ChatConversationRef {
    pub id: i32,
    pub title: String,
    pub provider: String,
    pub model: String,
    pub created_at: f64,
    pub updated_at: f64,
}

/// One stored turn, with the per-turn rendering metadata that lives beside
/// it in `chat_messages` but isn't part of `ChatTurn` itself.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct PersistedChatTurn {
    pub turn: ChatTurn,
    pub hit_round_cap: bool,
    /// JSON-encoded `NumberFlag[]` (TS-only type, `src/ai/numericValidator.ts`)
    /// -- `None` on every turn except a final Assistant text turn that
    /// actually had flags.
    pub number_flags_json: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct ChatConversationDetail {
    pub id: i32,
    pub title: String,
    pub provider: String,
    pub model: String,
    pub turns: Vec<PersistedChatTurn>,
}

fn to_ref(row: queries::ChatConversationRow) -> ChatConversationRef {
    ChatConversationRef {
        id: row.id as i32,
        title: row.title,
        provider: row.provider,
        model: row.model,
        created_at: row.created_at as f64,
        updated_at: row.updated_at as f64,
    }
}

/// Title is decided by the caller (the panel truncates the first user
/// message) -- this module has no opinion on how a good title looks.
pub fn create_conversation(
    db: &Db,
    title: &str,
    provider: &str,
    model: &str,
) -> Result<i32, ChatServiceError> {
    let conn = db.0.lock().map_err(|_| ChatServiceError::Poisoned)?;
    Ok(queries::insert_chat_conversation(&conn, title, provider, model, now_unix())? as i32)
}

pub fn list_conversations(db: &Db) -> Result<Vec<ChatConversationRef>, ChatServiceError> {
    let conn = db.0.lock().map_err(|_| ChatServiceError::Poisoned)?;
    Ok(queries::list_chat_conversations(&conn)?
        .into_iter()
        .map(to_ref)
        .collect())
}

pub fn get_conversation(
    db: &Db,
    id: i32,
) -> Result<Option<ChatConversationDetail>, ChatServiceError> {
    let conn = db.0.lock().map_err(|_| ChatServiceError::Poisoned)?;
    let id = id as i64;
    let Some(row) = queries::get_chat_conversation(&conn, id)? else {
        return Ok(None);
    };
    let turns = queries::get_chat_messages(&conn, id)?
        .into_iter()
        .map(|m| -> Result<PersistedChatTurn, ChatServiceError> {
            Ok(PersistedChatTurn {
                turn: serde_json::from_str(&m.turn_json)?,
                hit_round_cap: m.hit_round_cap,
                number_flags_json: m.number_flags_json,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok(Some(ChatConversationDetail {
        id: row.id as i32,
        title: row.title,
        provider: row.provider,
        model: row.model,
        turns,
    }))
}

/// Appends `turns` to `conversation_id` in order. `hit_round_cap`/
/// `number_flags_json` are stamped only on the last entry of `turns` (see
/// module doc comment); every earlier one gets the defaults regardless of
/// what's passed in, since only the caller's final synthesized Assistant
/// turn is ever a real candidate for either.
pub fn append_turns(
    db: &Db,
    conversation_id: i32,
    turns: &[ChatTurn],
    hit_round_cap: bool,
    number_flags_json: Option<&str>,
) -> Result<(), ChatServiceError> {
    if turns.is_empty() {
        return Ok(());
    }
    let conversation_id = conversation_id as i64;
    let last_index = turns.len() - 1;
    let messages = turns
        .iter()
        .enumerate()
        .map(|(i, t)| -> Result<queries::NewChatMessage, ChatServiceError> {
            Ok(queries::NewChatMessage {
                turn_json: serde_json::to_string(t)?,
                hit_round_cap: i == last_index && hit_round_cap,
                number_flags_json: if i == last_index {
                    number_flags_json.map(str::to_string)
                } else {
                    None
                },
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let mut conn = db.0.lock().map_err(|_| ChatServiceError::Poisoned)?;
    if queries::get_chat_conversation(&conn, conversation_id)?.is_none() {
        return Err(ChatServiceError::NotFound(conversation_id as i32));
    }
    Ok(queries::append_chat_messages(
        &mut conn,
        conversation_id,
        &messages,
        now_unix(),
    )?)
}

pub fn delete_conversation(db: &Db, id: i32) -> Result<(), ChatServiceError> {
    let conn = db.0.lock().map_err(|_| ChatServiceError::Poisoned)?;
    Ok(queries::delete_chat_conversation(&conn, id as i64)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_test_db;
    use std::sync::Mutex;

    fn test_db() -> Db {
        Db(Mutex::new(open_test_db()))
    }

    #[test]
    fn create_list_append_and_get_round_trip() {
        let db = test_db();
        let id = create_conversation(&db, "hello", "ollama", "qwen2.5:7b").unwrap();

        let convs = list_conversations(&db).unwrap();
        assert_eq!(convs.len(), 1);
        assert_eq!(convs[0].id, id);
        assert_eq!(convs[0].title, "hello");

        let turns = vec![
            ChatTurn::User {
                text: "hello".to_string(),
            },
            ChatTurn::Assistant {
                text: Some("hi there".to_string()),
                tool_calls: vec![],
            },
        ];
        append_turns(&db, id, &turns, true, Some("[]")).unwrap();

        let detail = get_conversation(&db, id).unwrap().unwrap();
        assert_eq!(detail.turns.len(), 2);
        assert!(!detail.turns[0].hit_round_cap);
        assert!(detail.turns[1].hit_round_cap);
        assert_eq!(detail.turns[1].number_flags_json.as_deref(), Some("[]"));

        match &detail.turns[1].turn {
            ChatTurn::Assistant { text, .. } => assert_eq!(text.as_deref(), Some("hi there")),
            other => panic!("expected Assistant turn, got {other:?}"),
        }
    }

    #[test]
    fn append_to_missing_conversation_errors() {
        let db = test_db();
        let turns = vec![ChatTurn::User {
            text: "x".to_string(),
        }];
        let err = append_turns(&db, 999, &turns, false, None).unwrap_err();
        assert!(matches!(err, ChatServiceError::NotFound(999)));
    }

    #[test]
    fn delete_conversation_removes_it_and_its_messages() {
        let db = test_db();
        let id = create_conversation(&db, "bye", "ollama", "qwen2.5:7b").unwrap();
        append_turns(
            &db,
            id,
            &[ChatTurn::User {
                text: "x".to_string(),
            }],
            false,
            None,
        )
        .unwrap();

        delete_conversation(&db, id).unwrap();
        assert!(list_conversations(&db).unwrap().is_empty());
        assert!(get_conversation(&db, id).unwrap().is_none());
    }
}
