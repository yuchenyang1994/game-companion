use std::sync::Arc;

use anyhow::Result;
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Path, State, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use companion_protocol::{AgentToServer, AppConfig, ProvidersConfig, UiCommand, UiEvent};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio::net::TcpListener;
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::ServeDir;

use crate::brain::BrainContext;
use crate::tools::HighResFrameResult;

#[derive(Debug, Deserialize)]
struct UpsertGamePayload {
    id: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    notes: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FetchVlmModelsPayload {
    #[serde(default)]
    adapter: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
}

pub fn build_router(ctx: Arc<BrainContext>, static_dir: Option<&str>) -> Router {
    let mut router = Router::new()
        .route("/api/health", get(health))
        .route("/api/state", get(get_state))
        .route("/api/config", get(get_config))
        .route("/api/config/providers", put(update_providers))
        .route("/api/vlm/models", post(fetch_vlm_models))
        .route("/api/models", get(list_models))
        .route("/api/models/{id}/download", post(download_model))
        .route("/api/models/{id}", delete(delete_model))
        .route("/api/games", get(list_games).post(upsert_game))
        .route("/api/games/{id}", delete(delete_game))
        .route("/api/games/{id}/activate", post(activate_game))
        .route("/api/sessions", get(list_sessions))
        .route("/api/summaries", get(list_summaries))
        .route("/ws/ui", get(ws_ui_handler))
        .route("/ws/agent", get(ws_agent_handler))
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods(Any)
                .allow_headers(Any),
        )
        .with_state(ctx);

    if let Some(dir) = static_dir {
        router = router.fallback_service(ServeDir::new(dir));
    }

    router
}

pub async fn serve(config: AppConfig) -> Result<()> {
    let bind_addr = config.server.bind_addr.clone();
    let static_dir = config.server.static_dir.clone();
    let ctx = BrainContext::new(config)?;
    let app = build_router(ctx, static_dir.as_deref());

    let listener = TcpListener::bind(&bind_addr).await?;
    tracing::info!(addr = %bind_addr, "companion-server listening");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn health() -> impl IntoResponse {
    Json(json!({ "status": "ok", "service": "companion-server" }))
}

async fn get_state(State(ctx): State<Arc<BrainContext>>) -> impl IntoResponse {
    Json(ctx.snapshot().await)
}

async fn get_config(State(ctx): State<Arc<BrainContext>>) -> impl IntoResponse {
    Json(ctx.redacted_config().await)
}

async fn update_providers(
    State(ctx): State<Arc<BrainContext>>,
    Json(providers): Json<ProvidersConfig>,
) -> impl IntoResponse {
    match ctx.reload_providers(providers).await {
        Ok(redacted) => (StatusCode::OK, Json(json!(redacted))).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn fetch_vlm_models(
    State(ctx): State<Arc<BrainContext>>,
    Json(payload): Json<FetchVlmModelsPayload>,
) -> impl IntoResponse {
    let saved_vlm = ctx.config.read().await.providers.vlm.clone();
    let api_key = payload
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            saved_vlm
                .api_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        })
        .or_else(|| {
            saved_vlm
                .api_key_env
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|env_name| std::env::var(env_name).ok())
                .map(|v| v.trim().to_string())
                .filter(|s| !s.is_empty())
        });

    let adapter = payload
        .adapter
        .as_deref()
        .or(saved_vlm.adapter.as_deref())
        .unwrap_or("openai")
        .trim()
        .to_ascii_lowercase();
    let base_url = payload
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/').to_string());

    match query_remote_vlm_models(&adapter, base_url.as_deref(), api_key.as_deref()).await {
        Ok(models) => (StatusCode::OK, Json(json!({ "models": models }))).into_response(),
        Err(err) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn query_remote_vlm_models(
    adapter: &str,
    base_url: Option<&str>,
    api_key: Option<&str>,
) -> Result<Vec<String>> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .build()?;

    let (url, use_gemini_query_key, use_anthropic_headers) = match (adapter, base_url) {
        ("gemini", None) => (
            "https://generativelanguage.googleapis.com/v1beta/models".to_string(),
            true,
            false,
        ),
        ("anthropic", None) => (
            "https://api.anthropic.com/v1/models".to_string(),
            false,
            true,
        ),
        ("deepseek", None) => ("https://api.deepseek.com/models".to_string(), false, false),
        ("ollama", None) => (
            "http://127.0.0.1:11434/v1/models".to_string(),
            false,
            false,
        ),
        ("openai" | "openai_compat" | "openrouter" | "", None) => (
            "https://api.openai.com/v1/models".to_string(),
            false,
            false,
        ),
        (_, Some(custom)) => {
            let trimmed = custom.trim_end_matches('/');
            let endpoint = if trimmed.ends_with("/models") {
                trimmed.to_string()
            } else {
                format!("{trimmed}/models")
            };
            (endpoint, false, adapter == "anthropic")
        }
        (_, None) => (
            "https://api.openai.com/v1/models".to_string(),
            false,
            false,
        ),
    };

    let req_url = if use_gemini_query_key {
        let key = api_key.ok_or_else(|| anyhow::anyhow!("请先填写 Gemini API Key 再拉取模型列表"))?;
        reqwest::Url::parse_with_params(&url, &[("key", key)])?
    } else {
        reqwest::Url::parse(&url)?
    };

    let mut req = client.get(req_url);
    if !use_gemini_query_key {
        if let Some(key) = api_key {
            req = req.bearer_auth(key);
            if use_anthropic_headers {
                req = req
                    .header("x-api-key", key)
                    .header("anthropic-version", "2023-06-01");
            }
        } else if adapter != "ollama" {
            anyhow::bail!("请先填写 API Key 再拉取该供应商的模型列表");
        }
    }

    let resp = req.send().await?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let snippet: String = body.chars().take(180).collect();
        anyhow::bail!("拉取模型失败 (HTTP {status}): {snippet}");
    }

    let val: serde_json::Value = serde_json::from_str(&body)
        .map_err(|e| anyhow::anyhow!("解析模型列表响应失败: {e}"))?;
    let mut ids = Vec::new();

    if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(id) = item
                .get("id")
                .or_else(|| item.get("name"))
                .and_then(|v| v.as_str())
            {
                ids.push(id.to_string());
            }
        }
    } else if let Some(arr) = val.get("models").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(raw) = item
                .get("id")
                .or_else(|| item.get("name"))
                .and_then(|v| v.as_str())
            {
                ids.push(raw.strip_prefix("models/").unwrap_or(raw).to_string());
            }
        }
    } else if let Some(arr) = val.as_array() {
        for item in arr {
            if let Some(id) = item
                .as_str()
                .or_else(|| item.get("id").and_then(|v| v.as_str()))
            {
                ids.push(id.to_string());
            }
        }
    }

    ids.sort();
    ids.dedup();
    Ok(ids)
}

async fn list_models(State(ctx): State<Arc<BrainContext>>) -> impl IntoResponse {
    Json(ctx.models.list_models())
}

async fn download_model(
    State(ctx): State<Arc<BrainContext>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let ctx_done = Arc::clone(&ctx);
    match ctx.models.start_download(&id, move |kind, dir| async move {
        ctx_done.reload_local_voice_provider(&kind, Some(dir)).await;
    }) {
        Ok(info) => (StatusCode::ACCEPTED, Json(json!(info))).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn delete_model(
    State(ctx): State<Arc<BrainContext>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let kind = ctx
        .models
        .list_models()
        .into_iter()
        .find(|m| m.id == id)
        .map(|m| m.kind);
    match ctx.models.delete_model(&id) {
        Ok(()) => {
            if let Some(k) = kind {
                ctx.reload_local_voice_provider(&k, None).await;
            }
            (StatusCode::OK, Json(json!(ctx.models.list_models()))).into_response()
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn list_games(State(ctx): State<Arc<BrainContext>>) -> impl IntoResponse {
    match ctx.list_games() {
        Ok(games) => (StatusCode::OK, Json(json!(games))).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn upsert_game(
    State(ctx): State<Arc<BrainContext>>,
    Json(payload): Json<UpsertGamePayload>,
) -> impl IntoResponse {
    match ctx
        .upsert_game(&payload.id, payload.display_name, payload.notes)
        .await
    {
        Ok(game) => (StatusCode::OK, Json(json!(game))).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn delete_game(
    State(ctx): State<Arc<BrainContext>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match ctx.delete_game(&id).await {
        Ok(deleted) => (StatusCode::OK, Json(json!({ "deleted": deleted }))).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn activate_game(
    State(ctx): State<Arc<BrainContext>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match ctx.switch_active_game(&id, None).await {
        Ok(game) => (StatusCode::OK, Json(json!(game))).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn list_sessions(State(ctx): State<Arc<BrainContext>>) -> impl IntoResponse {
    match ctx.list_sessions(20) {
        Ok(sessions) => (StatusCode::OK, Json(json!(sessions))).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn list_summaries(State(ctx): State<Arc<BrainContext>>) -> impl IntoResponse {
    match ctx.list_active_summaries().await {
        Ok((overview, recent_l1)) => (
            StatusCode::OK,
            Json(json!({ "game_overview": overview, "recent_summaries": recent_l1 })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn ws_ui_handler(
    ws: WebSocketUpgrade,
    State(ctx): State<Arc<BrainContext>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ui_socket(socket, ctx))
}

async fn handle_ui_socket(socket: WebSocket, ctx: Arc<BrainContext>) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = ctx.ui_tx.subscribe();

    let snapshot = UiEvent::StateSnapshot {
        state: ctx.snapshot().await,
    };
    if let Ok(payload) = serde_json::to_string(&snapshot) {
        if sender.send(Message::Text(payload.into())).await.is_err() {
            return;
        }
    }

    let send_task = tokio::spawn(async move {
        while let Ok(event) = rx.recv().await {
            if let Ok(payload) = serde_json::to_string(&event) {
                if sender.send(Message::Text(payload.into())).await.is_err() {
                    break;
                }
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        if let Message::Text(text) = msg {
            if let Ok(cmd) = serde_json::from_str::<UiCommand>(&text) {
                ctx.handle_ui_command(cmd).await;
            }
        }
    }

    send_task.abort();
}

async fn ws_agent_handler(
    ws: WebSocketUpgrade,
    State(ctx): State<Arc<BrainContext>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_agent_socket(socket, ctx))
}

async fn handle_agent_socket(socket: WebSocket, ctx: Arc<BrainContext>) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = ctx.agent_tx.subscribe();
    ctx.set_agent_connected(true).await;

    let send_task = tokio::spawn(async move {
        while let Ok(cmd) = rx.recv().await {
            if let Ok(payload) = serde_json::to_string(&cmd) {
                if sender.send(Message::Text(payload.into())).await.is_err() {
                    break;
                }
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        if let Message::Text(text) = msg {
            match serde_json::from_str::<AgentToServer>(&text) {
                Ok(AgentToServer::Hello {
                    agent_id,
                    hostname,
                    platform,
                }) => {
                    tracing::info!(%agent_id, %hostname, %platform, "agent registered");
                }
                Ok(AgentToServer::TriggerFrameBatch {
                    reason,
                    context_hint,
                    input_summary,
                    frames_b64,
                    ..
                }) => {
                    tracing::info!(%reason, frames = frames_b64.len(), "received proactive trigger frames");
                    let ctx_clone = Arc::clone(&ctx);
                    tokio::spawn(async move {
                        ctx_clone
                            .handle_proactive_trigger(reason, context_hint, input_summary, frames_b64)
                            .await;
                    });
                }
                Ok(AgentToServer::HighResFrameResponse {
                    request_id,
                    frame_b64,
                    width,
                    height,
                    input_summary,
                    error,
                }) => {
                    ctx.resolve_highres_frame(
                        &request_id,
                        HighResFrameResult {
                            frame_b64,
                            width,
                            height,
                            input_summary,
                            error,
                        },
                    )
                    .await;
                }
                Ok(AgentToServer::VisionStatus { metrics }) => {
                    ctx.update_vision_status(metrics).await;
                }
                Ok(AgentToServer::UserSpeechAudio {
                    sample_rate,
                    source,
                    pcm16_b64,
                    frames_b64,
                    input_summary,
                }) => {
                    tracing::info!(
                        sample_rate,
                        %source,
                        frames = frames_b64.len(),
                        "received user speech slice"
                    );
                    let ctx_clone = Arc::clone(&ctx);
                    tokio::spawn(async move {
                        ctx_clone
                            .handle_user_speech_audio(
                                sample_rate,
                                source,
                                pcm16_b64,
                                frames_b64,
                                input_summary,
                            )
                            .await;
                    });
                }
                Ok(AgentToServer::BargeIn { turn_id }) => {
                    tracing::info!(turn_id, "agent reported barge-in");
                    ctx.handle_ui_command(UiCommand::Interrupt).await;
                }
                Ok(AgentToServer::PttStateChanged {
                    active,
                    trigger_label,
                }) => {
                    tracing::info!(active, %trigger_label, "agent PTT state changed");
                    ctx.handle_ptt_state(active, trigger_label).await;
                }
                Ok(AgentToServer::HotkeyCaptured { target, binding }) => {
                    tracing::info!(%target, label = %binding.label, "captured custom hotkey");
                    ctx.handle_hotkey_captured(target, binding).await;
                }
                Ok(AgentToServer::AudioInputDevices {
                    devices,
                    selected_device,
                }) => {
                    tracing::info!(count = devices.len(), ?selected_device, "received agent audio input devices");
                    ctx.handle_audio_input_devices(devices, selected_device).await;
                }
                Ok(AgentToServer::Heartbeat { .. }) => {}
                Err(err) => {
                    tracing::warn!(error = %err, "invalid agent payload");
                }
            }
        }
    }

    send_task.abort();
    ctx.set_agent_connected(false).await;
}
