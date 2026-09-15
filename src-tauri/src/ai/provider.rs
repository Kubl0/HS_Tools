//! Chat provider clients (docs/SPEC.md §6, §10 "AI provider default").
//!
//! Three wire formats behind one normalized interface: `Ollama` and
//! `OpenAiCompat` both speak the OpenAI `chat/completions` streaming shape
//! (Ollama's own `/v1/chat/completions` compatibility endpoint, confirmed
//! live against this machine's real Ollama install and against
//! docs.ollama.com before writing this -- see the M5 implementation notes);
//! `Anthropic` speaks the native Messages API. All three normalize into the
//! same `AiStreamEventKind` the frontend consumes, so the tool-use loop
//! (owned by the frontend, since tool *execution* is just invoking the same
//! `#[tauri::command]`s the rest of the app already calls) never branches on
//! provider.
//!
//! Every outbound request happens here, in Rust -- never in the webview.
//! `settings::get_ai_api_key` is `pub(crate)`-only, same write-only pattern
//! as the Hypixel/Coflnet keys (CLAUDE.md: "UI never touches the network");
//! `Ollama` never reads it at all.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use thiserror::Error;

use crate::settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Ollama,
    OpenAiCompat,
    Anthropic,
}

/// One turn of normalized conversation history, provider-agnostic.
/// `build_openai_messages`/`build_anthropic_messages` each reshape this into
/// their own wire format -- OpenAI-style: one `role: "tool"` message per
/// result; Anthropic: consecutive `ToolResult` turns collapse into a single
/// `user` message carrying multiple `tool_result` blocks (the API rejects
/// separate messages for those).
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatTurn {
    System {
        text: String,
    },
    User {
        text: String,
    },
    Assistant {
        text: Option<String>,
        #[serde(default)]
        tool_calls: Vec<ToolCall>,
    },
    ToolResult {
        tool_call_id: String,
        name: String,
        content: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// JSON-encoded object, not `serde_json::Value` -- specta's own
    /// `serde_json::Number` mapping always models an `i64`/`u64` arm, which
    /// trips its BigInt-export guard (CLAUDE.md's i64-narrowing rule)
    /// regardless of whether real arguments ever get that large. Same
    /// string-blob-crossing-IPC pattern this codebase already uses for
    /// `attributes_json`/`data_json`/`breakdown_json`.
    pub arguments_json: String,
}

/// One entry of the outgoing tool list -- `ai::tools::list_ai_tools` builds
/// these from real service-layer types via `schemars`, never hand-typed.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct AiToolDef {
    pub name: String,
    pub description: String,
    /// JSON-encoded schema object -- see `ToolCall::arguments_json` for why.
    pub input_schema_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct ChatConfig {
    pub provider: ProviderKind,
    pub base_url: String,
    pub model: String,
    /// `<= 0` means "use the provider's own default" (see each builder).
    pub max_tokens: i32,
}

#[derive(Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct AiStreamEvent {
    pub request_id: String,
    pub kind: AiStreamEventKind,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AiStreamEventKind {
    TextDelta {
        text: String,
    },
    /// Emitted once per tool call, fully accumulated -- not streamed
    /// argument-by-argument. Both wire formats only make the complete
    /// arguments known at a block/response boundary (Anthropic:
    /// `content_block_stop`; OpenAI-compat: `finish_reason`/stream end), and
    /// tool-call arguments are short JSON, not worth a finer-grained event
    /// contract for the chip UI this feeds (§8 M5).
    ToolCallReady {
        id: String,
        name: String,
        /// JSON-encoded object -- see `ToolCall::arguments_json`.
        arguments_json: String,
    },
    Done {
        stop_reason: String,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("no API key configured for this provider")]
    MissingApiKey,
    #[error("keychain error: {0}")]
    Settings(#[from] settings::SettingsError),
    #[error("provider returned an error: {0}")]
    Api(String),
}

fn http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(crate::ingest::USER_AGENT)
            .build()
            .expect("failed to build reqwest client")
    })
}

// Event emission lives in `commands::stream_ai_chat`, the only real Tauri
// caller -- everything below just calls `on_event`, so the whole streaming
// path is callable from a plain temp bin with no running Tauri app (this
// project's own established pattern for exercising real logic when
// `cargo test` and the GUI aren't available, docs/SPEC.md §9).

/// Splits an SSE buffer on blank-line-delimited events, leaving any trailing
/// partial event in `buf` for the next chunk -- both providers' streams use
/// this same framing.
fn drain_sse_events(buf: &mut String) -> Vec<String> {
    let mut events = Vec::new();
    while let Some(pos) = buf.find("\n\n") {
        let raw = buf[..pos].to_string();
        buf.drain(..pos + 2);
        events.push(raw);
    }
    events
}

fn sse_data_lines(raw: &str) -> impl Iterator<Item = &str> {
    raw.lines().filter_map(|line| line.strip_prefix("data: "))
}

pub async fn stream_chat(
    cfg: &ChatConfig,
    turns: &[ChatTurn],
    tools: &[AiToolDef],
    on_event: &mut (dyn FnMut(AiStreamEventKind) + Send),
) -> Result<(), ProviderError> {
    match cfg.provider {
        ProviderKind::Ollama | ProviderKind::OpenAiCompat => {
            stream_openai_compat(cfg, turns, tools, on_event).await
        }
        ProviderKind::Anthropic => stream_anthropic(cfg, turns, tools, on_event).await,
    }
}

// --- OpenAI-compatible wire format (Ollama + generic/OpenRouter) --------

fn build_openai_messages(turns: &[ChatTurn]) -> Vec<Json> {
    turns
        .iter()
        .map(|t| match t {
            ChatTurn::System { text } => serde_json::json!({"role": "system", "content": text}),
            ChatTurn::User { text } => serde_json::json!({"role": "user", "content": text}),
            ChatTurn::Assistant { text, tool_calls } => {
                let mut msg = serde_json::json!({
                    "role": "assistant",
                    "content": text.clone().unwrap_or_default(),
                });
                if !tool_calls.is_empty() {
                    msg["tool_calls"] = Json::Array(
                        tool_calls
                            .iter()
                            .map(|tc| {
                                serde_json::json!({
                                    "id": tc.id,
                                    "type": "function",
                                    "function": {
                                        "name": tc.name,
                                        "arguments": tc.arguments_json,
                                    }
                                })
                            })
                            .collect(),
                    );
                }
                msg
            }
            ChatTurn::ToolResult {
                tool_call_id,
                content,
                ..
            } => serde_json::json!({
                "role": "tool",
                "tool_call_id": tool_call_id,
                "content": content,
            }),
        })
        .collect()
}

fn build_openai_tools(tools: &[AiToolDef]) -> Vec<Json> {
    tools
        .iter()
        .map(|t| {
            let parameters: Json = serde_json::from_str(&t.input_schema_json)
                .unwrap_or(Json::Object(Default::default()));
            serde_json::json!({
                "type": "function",
                "function": {
                    "name": t.name,
                    "description": t.description,
                    "parameters": parameters,
                }
            })
        })
        .collect()
}

async fn stream_openai_compat(
    cfg: &ChatConfig,
    turns: &[ChatTurn],
    tools: &[AiToolDef],
    on_event: &mut (dyn FnMut(AiStreamEventKind) + Send),
) -> Result<(), ProviderError> {
    let url = format!("{}/v1/chat/completions", cfg.base_url.trim_end_matches('/'));
    // Ollama ignores the value entirely but the OpenAI-compat client shape
    // requires *a* bearer token be sent (confirmed against docs.ollama.com
    // before writing this) -- "ollama" is the documented placeholder.
    let api_key = if cfg.provider == ProviderKind::Ollama {
        "ollama".to_string()
    } else {
        settings::get_ai_api_key()?.ok_or(ProviderError::MissingApiKey)?
    };

    let mut body = serde_json::json!({
        "model": cfg.model,
        "stream": true,
        "messages": build_openai_messages(turns),
    });
    if cfg.max_tokens > 0 {
        body["max_tokens"] = Json::from(cfg.max_tokens);
    }
    if !tools.is_empty() {
        body["tools"] = Json::Array(build_openai_tools(tools));
    }

    let mut resp = http_client()
        .post(&url)
        .bearer_auth(api_key)
        .json(&body)
        .send()
        .await?;

    if let Err(e) = resp.error_for_status_ref() {
        let text = resp.text().await.unwrap_or_default();
        let msg = format!("{e}: {text}");
        on_event(AiStreamEventKind::Error { message: msg.clone() });
        return Err(ProviderError::Api(msg));
    }

    let mut buf = String::new();
    // OpenAI-format tool-call deltas are keyed by array `index`, not `id` --
    // the id only ever appears on that index's first fragment.
    let mut tool_calls: HashMap<u64, (Option<String>, String, String)> = HashMap::new();
    let mut stop_reason = "end_turn".to_string();

    while let Some(chunk) = resp.chunk().await? {
        buf.push_str(&String::from_utf8_lossy(&chunk));
        for raw in drain_sse_events(&mut buf) {
            for data in sse_data_lines(&raw) {
                if data == "[DONE]" {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Json>(data) else {
                    continue;
                };
                let Some(choice) = v.get("choices").and_then(|c| c.get(0)) else {
                    continue;
                };
                if let Some(reason) = choice.get("finish_reason").and_then(|r| r.as_str()) {
                    stop_reason = reason.to_string();
                }
                let Some(delta) = choice.get("delta") else {
                    continue;
                };
                if let Some(text) = delta.get("content").and_then(|c| c.as_str()) {
                    if !text.is_empty() {
                        on_event(AiStreamEventKind::TextDelta {
                            text: text.to_string(),
                        });
                    }
                }
                if let Some(calls) = delta.get("tool_calls").and_then(|c| c.as_array()) {
                    for call in calls {
                        let index = call.get("index").and_then(|i| i.as_u64()).unwrap_or(0);
                        let entry = tool_calls.entry(index).or_insert((
                            None,
                            String::new(),
                            String::new(),
                        ));
                        if let Some(id) = call.get("id").and_then(|i| i.as_str()) {
                            entry.0 = Some(id.to_string());
                        }
                        if let Some(name) = call
                            .get("function")
                            .and_then(|f| f.get("name"))
                            .and_then(|n| n.as_str())
                        {
                            entry.1 = name.to_string();
                        }
                        if let Some(args) = call
                            .get("function")
                            .and_then(|f| f.get("arguments"))
                            .and_then(|a| a.as_str())
                        {
                            entry.2.push_str(args);
                        }
                    }
                }
            }
        }
    }

    let mut indices: Vec<&u64> = tool_calls.keys().collect();
    indices.sort();
    for idx in indices {
        let (id, name, args_buf) = &tool_calls[idx];
        // Validate, but pass the model's own raw JSON straight through
        // rather than re-serializing a re-parsed value -- no information to
        // gain from the round trip, and a re-serialize could reorder keys.
        let arguments_json = if serde_json::from_str::<Json>(args_buf).is_ok() {
            args_buf.clone()
        } else {
            "{}".to_string()
        };
        on_event(AiStreamEventKind::ToolCallReady {
            id: id.clone().unwrap_or_else(|| format!("call_{idx}")),
            name: name.clone(),
            arguments_json,
        });
    }

    on_event(AiStreamEventKind::Done { stop_reason });
    Ok(())
}

// --- Anthropic native wire format (opt-in, §10) --------------------------

fn build_anthropic_system(turns: &[ChatTurn]) -> Option<String> {
    let system: Vec<&str> = turns
        .iter()
        .filter_map(|t| match t {
            ChatTurn::System { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    if system.is_empty() {
        None
    } else {
        Some(system.join("\n\n"))
    }
}

fn build_anthropic_messages(turns: &[ChatTurn]) -> Vec<Json> {
    let mut messages = Vec::new();
    let mut pending_tool_results: Vec<Json> = Vec::new();

    let flush = |pending: &mut Vec<Json>, messages: &mut Vec<Json>| {
        if !pending.is_empty() {
            messages.push(serde_json::json!({
                "role": "user",
                "content": std::mem::take(pending),
            }));
        }
    };

    for t in turns {
        match t {
            ChatTurn::System { .. } => {} // carried as the top-level `system` field instead
            ChatTurn::User { text } => {
                flush(&mut pending_tool_results, &mut messages);
                messages.push(serde_json::json!({"role": "user", "content": text}));
            }
            ChatTurn::Assistant { text, tool_calls } => {
                flush(&mut pending_tool_results, &mut messages);
                let mut content = Vec::new();
                if let Some(text) = text {
                    if !text.is_empty() {
                        content.push(serde_json::json!({"type": "text", "text": text}));
                    }
                }
                for tc in tool_calls {
                    let input: Json = serde_json::from_str(&tc.arguments_json)
                        .unwrap_or(Json::Object(Default::default()));
                    content.push(serde_json::json!({
                        "type": "tool_use",
                        "id": tc.id,
                        "name": tc.name,
                        "input": input,
                    }));
                }
                messages.push(serde_json::json!({"role": "assistant", "content": content}));
            }
            ChatTurn::ToolResult {
                tool_call_id,
                content,
                is_error,
                ..
            } => {
                pending_tool_results.push(serde_json::json!({
                    "type": "tool_result",
                    "tool_use_id": tool_call_id,
                    "content": content,
                    "is_error": is_error,
                }));
            }
        }
    }
    flush(&mut pending_tool_results, &mut messages);
    messages
}

fn build_anthropic_tools(tools: &[AiToolDef]) -> Vec<Json> {
    tools
        .iter()
        .map(|t| {
            let input_schema: Json = serde_json::from_str(&t.input_schema_json)
                .unwrap_or(Json::Object(Default::default()));
            serde_json::json!({
                "name": t.name,
                "description": t.description,
                "input_schema": input_schema,
            })
        })
        .collect()
}

async fn stream_anthropic(
    cfg: &ChatConfig,
    turns: &[ChatTurn],
    tools: &[AiToolDef],
    on_event: &mut (dyn FnMut(AiStreamEventKind) + Send),
) -> Result<(), ProviderError> {
    let api_key = settings::get_ai_api_key()?.ok_or(ProviderError::MissingApiKey)?;

    let mut body = serde_json::json!({
        "model": cfg.model,
        "max_tokens": if cfg.max_tokens > 0 { cfg.max_tokens } else { 8192 },
        "stream": true,
        "messages": build_anthropic_messages(turns),
    });
    if let Some(system) = build_anthropic_system(turns) {
        body["system"] = Json::String(system);
    }
    if !tools.is_empty() {
        body["tools"] = Json::Array(build_anthropic_tools(tools));
    }

    let mut resp = http_client()
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .json(&body)
        .send()
        .await?;

    if let Err(e) = resp.error_for_status_ref() {
        let text = resp.text().await.unwrap_or_default();
        let msg = format!("{e}: {text}");
        on_event(AiStreamEventKind::Error { message: msg.clone() });
        return Err(ProviderError::Api(msg));
    }

    let mut buf = String::new();
    // index -> (block_type, id, name, text/json accumulator)
    let mut blocks: HashMap<u64, (String, Option<String>, Option<String>, String)> =
        HashMap::new();
    let mut stop_reason = "end_turn".to_string();

    while let Some(chunk) = resp.chunk().await? {
        buf.push_str(&String::from_utf8_lossy(&chunk));
        for raw in drain_sse_events(&mut buf) {
            for data in sse_data_lines(&raw) {
                let Ok(v) = serde_json::from_str::<Json>(data) else {
                    continue;
                };
                match v.get("type").and_then(|t| t.as_str()).unwrap_or("") {
                    "content_block_start" => {
                        let index = v.get("index").and_then(|i| i.as_u64()).unwrap_or(0);
                        if let Some(block) = v.get("content_block") {
                            let block_type = block
                                .get("type")
                                .and_then(|t| t.as_str())
                                .unwrap_or("text")
                                .to_string();
                            let id = block.get("id").and_then(|i| i.as_str()).map(String::from);
                            let name =
                                block.get("name").and_then(|n| n.as_str()).map(String::from);
                            blocks.insert(index, (block_type, id, name, String::new()));
                        }
                    }
                    "content_block_delta" => {
                        let index = v.get("index").and_then(|i| i.as_u64()).unwrap_or(0);
                        if let Some(delta) = v.get("delta") {
                            match delta.get("type").and_then(|t| t.as_str()) {
                                Some("text_delta") => {
                                    if let Some(text) =
                                        delta.get("text").and_then(|t| t.as_str())
                                    {
                                        on_event(AiStreamEventKind::TextDelta {
                                            text: text.to_string(),
                                        });
                                    }
                                }
                                Some("input_json_delta") => {
                                    if let Some(entry) = blocks.get_mut(&index) {
                                        if let Some(partial) =
                                            delta.get("partial_json").and_then(|p| p.as_str())
                                        {
                                            entry.3.push_str(partial);
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    "content_block_stop" => {
                        let index = v.get("index").and_then(|i| i.as_u64()).unwrap_or(0);
                        if let Some((block_type, id, name, buf)) = blocks.remove(&index) {
                            if block_type == "tool_use" {
                                let arguments_json = if serde_json::from_str::<Json>(&buf).is_ok()
                                {
                                    buf
                                } else {
                                    "{}".to_string()
                                };
                                on_event(AiStreamEventKind::ToolCallReady {
                                    id: id.unwrap_or_default(),
                                    name: name.unwrap_or_default(),
                                    arguments_json,
                                });
                            }
                        }
                    }
                    "message_delta" => {
                        if let Some(reason) = v
                            .get("delta")
                            .and_then(|d| d.get("stop_reason"))
                            .and_then(|r| r.as_str())
                        {
                            stop_reason = reason.to_string();
                        }
                    }
                    "error" => {
                        let msg = v
                            .get("error")
                            .and_then(|e| e.get("message"))
                            .and_then(|m| m.as_str())
                            .unwrap_or("unknown error")
                            .to_string();
                        on_event(AiStreamEventKind::Error { message: msg.clone() });
                        return Err(ProviderError::Api(msg));
                    }
                    _ => {}
                }
            }
        }
    }

    on_event(AiStreamEventKind::Done { stop_reason });
    Ok(())
}

// --- Ollama capability detection (§0 rule 5 / §9-style "don't improvise") -

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
pub struct OllamaStatus {
    /// `false` when the server itself isn't reachable at `base_url` -- every
    /// other field is meaningless in that case.
    pub running: bool,
    pub installed_models: Vec<String>,
    /// `None` when `model` isn't in `installed_models` at all (not pulled).
    pub model_supports_tools: Option<bool>,
}

#[derive(Deserialize)]
struct TagsResponse {
    #[serde(default)]
    models: Vec<TagsModel>,
}

#[derive(Deserialize)]
struct TagsModel {
    name: String,
    #[serde(default)]
    capabilities: Vec<String>,
}

/// Checked live against a real local Ollama install before being written
/// (docs/SPEC.md §8 M5 notes): `GET /api/tags` returns every installed
/// model's name *and* its `capabilities` array in one call, so this needs no
/// separate `/api/show` round trip. `"tools"` in that array is exactly what
/// `ollama show <model>`'s own "Capabilities" section reports, and is the
/// one thing that must be true before this app ever hands that model a tool
/// list -- a model without it will not emit `tool_calls`, only prose that
/// looks like an answer but was never checked against real data (CLAUDE.md
/// rule 1).
pub async fn check_ollama_status(base_url: &str, model: &str) -> OllamaStatus {
    let url = format!("{}/api/tags", base_url.trim_end_matches('/'));
    let empty = || OllamaStatus {
        running: false,
        installed_models: Vec::new(),
        model_supports_tools: None,
    };
    let Ok(resp) = http_client().get(&url).send().await else {
        return empty();
    };
    let Ok(parsed) = resp.json::<TagsResponse>().await else {
        return empty();
    };
    let model_supports_tools = parsed
        .models
        .iter()
        .find(|m| m.name == model)
        .map(|m| m.capabilities.iter().any(|c| c == "tools"));
    OllamaStatus {
        running: true,
        installed_models: parsed.models.into_iter().map(|m| m.name).collect(),
        model_supports_tools,
    }
}
