-- AI chat conversation history (docs/SPEC.md §6, §8 M5 5c). One row per
-- conversation; `title` is the first user message, truncated -- there is no
-- rename flow yet. `provider`/`model` record what the conversation was
-- actually run against, for display only (switching provider mid-app never
-- rewrites past rows).
CREATE TABLE IF NOT EXISTS chat_conversations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

-- One row per `ChatTurn` (ai::provider), in `seq` order, verbatim as
-- JSON -- same "arbitrary JSON crosses IPC/storage as a string" convention
-- already used for `arguments_json`/`input_schema_json` etc., rather than a
-- column per turn kind. `hit_round_cap`/`number_flags_json` are only ever
-- set on the final synthesized Assistant turn of a user-message cycle (see
-- `services::chat`'s doc comment) -- 0/NULL on every other row.
CREATE TABLE IF NOT EXISTS chat_messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    conversation_id INTEGER NOT NULL REFERENCES chat_conversations(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    turn_json TEXT NOT NULL,
    hit_round_cap INTEGER NOT NULL DEFAULT 0,
    number_flags_json TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_chat_messages_conversation ON chat_messages(conversation_id, seq);
