use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Utc;
use companion_agent_core::{AgentConfig, AgentEvent, AgentSession, CompactionConfig};
use companion_llm::{
    ContentPart, GenAiClient, LlmClient, LlmRequest, LlmStreamEvent, Message, MockLlmClient,
    ModelEndpoint,
};
use companion_protocol::{
    AppConfig, AudioInputDevice, ChatMessage, Chattiness, CompanionState, CropRegion,
    DEFAULT_GAME_ID, FsmState, GameProfile, HotkeyBinding, InputWindowSummary, ProvidersConfig,
    PttConfig, RedactedAppConfig, RedactedProvidersConfig, ServerToAgent, SessionInfo,
    SummaryEntry, UiCommand, UiEvent, VisionMetrics, VlmConfig,
};
use companion_store::{AppPaths, SqliteStore};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, RwLock, broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::models::ModelManager;
use crate::proactive::{ProactiveGateState, parse_proactive_decision};
use crate::providers::audio_codec::{decode_pcm16_b64, encode_pcm16_b64};
use crate::providers::search::{SearchProvider, build_search_provider};
use crate::providers::sentence::{SentenceSplitter, strip_emojis};
use crate::providers::stt::{SttProvider, build_stt_provider};
use crate::providers::tts::{TtsProvider, build_tts_provider};
use crate::tools::{FrameRequester, HighResFrameResult, SwitchGameRequest, build_default_registry};

const MAX_UI_MESSAGES: usize = 60;
const SETTING_PROVIDERS: &str = "providers";
const SETTING_PREFS: &str = "agent_prefs";
const SETTING_PTT: &str = "ptt_config";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedPrefs {
    muted: bool,
    chattiness: Chattiness,
    active_game_id: String,
    #[serde(default)]
    selected_audio_input: Option<String>,
}

pub struct BrainContext {
    pub store: SqliteStore,
    pub models: Arc<ModelManager>,
    pub config: RwLock<AppConfig>,
    pub state: Arc<RwLock<CompanionState>>,
    pub ui_tx: broadcast::Sender<UiEvent>,
    pub agent_tx: broadcast::Sender<ServerToAgent>,
    pub stt: RwLock<Arc<dyn SttProvider>>,
    pub tts: RwLock<Arc<dyn TtsProvider>>,
    pub search: Arc<RwLock<Arc<dyn SearchProvider>>>,
    pub frame_requester: FrameRequester,
    llm_runtime: RwLock<(ModelEndpoint, Arc<dyn LlmClient>)>,
    proactive_gate: Mutex<ProactiveGateState>,
    session: Mutex<AgentSession>,
    steering_tx: mpsc::UnboundedSender<String>,
    switch_rx: Mutex<mpsc::UnboundedReceiver<SwitchGameRequest>>,
    active_cancel: Mutex<Option<CancellationToken>>,
}

impl BrainContext {
    pub fn new(mut config: AppConfig) -> Result<Arc<Self>> {
        let paths = AppPaths::resolve(
            config.server.data_dir.as_deref(),
            config.server.db_path.as_deref(),
        )?;
        paths.ensure_dirs()?;
        tracing::info!(db_path = %paths.db_path.display(), "opening sqlite database");
        let store = SqliteStore::open(&paths.db_path)?;
        let models = Arc::new(ModelManager::new(paths.models_dir.clone()));

        // 从 SQLite 恢复用户在 UI 持久化过的 Provider 设置（含 API Key）
        if let Some(saved_providers) = store.get_setting_json::<ProvidersConfig>(SETTING_PROVIDERS)? {
            config.providers = saved_providers;
        }
        if config
            .providers
            .stt
            .model_dir
            .as_deref()
            .map(str::trim)
            .is_none_or(str::is_empty)
        {
            config.providers.stt.model_dir = Some(
                models
                    .default_dir_for_kind("stt")
                    .to_string_lossy()
                    .to_string(),
            );
        }
        if config
            .providers
            .tts
            .model_dir
            .as_deref()
            .map(str::trim)
            .is_none_or(str::is_empty)
        {
            config.providers.tts.model_dir = Some(
                models
                    .default_dir_for_kind("tts")
                    .to_string_lossy()
                    .to_string(),
            );
        }
        if let Some(saved_ptt) = store.get_setting_json::<PttConfig>(SETTING_PTT)? {
            config.agent.ptt = saved_ptt;
        }

        let saved_prefs = store.get_setting_json::<PersistedPrefs>(SETTING_PREFS)?;
        let active_game_id = saved_prefs
            .as_ref()
            .map(|p| p.active_game_id.clone())
            .unwrap_or_else(|| DEFAULT_GAME_ID.to_string());
        let muted = saved_prefs.as_ref().map(|p| p.muted).unwrap_or(false);
        let chattiness = saved_prefs
            .as_ref()
            .map(|p| p.chattiness)
            .unwrap_or(config.agent.chattiness);
        let selected_audio_input = saved_prefs
            .as_ref()
            .and_then(|p| p.selected_audio_input.clone());

        let active_game = store
            .get_game(&active_game_id)?
            .unwrap_or_else(GameProfile::default);
        let games = store.list_games()?;
        let active_session = store.get_or_create_active_session(&active_game.id)?;
        let active_llm_messages = store.load_active_llm_messages(&active_session.id)?;
        let recent_messages = store.load_recent_ui_messages(&active_session.id, MAX_UI_MESSAGES)?;
        let active_summaries = store.load_active_summaries(&active_game.id)?;

        let initial_state = CompanionState {
            run_mode: config.mode,
            fsm_state: FsmState::Idle,
            agent_connected: false,
            muted,
            chattiness,
            active_game: active_game.clone(),
            games,
            active_session_id: Some(active_session.id.clone()),
            session_input_tokens: active_session.input_tokens,
            session_output_tokens: active_session.output_tokens,
            turn_id: 0,
            game_overview: active_summaries.game_overview.clone(),
            recent_summaries: active_summaries.recent_l1.clone(),
            recent_messages,
            vision: None,
            ptt_active: false,
            vad_enabled: false,
            ptt_config: config.agent.ptt.clone(),
            audio_input_devices: Vec::new(),
            selected_audio_input,
        };

        let state = Arc::new(RwLock::new(initial_state));
        let (ui_tx, _) = broadcast::channel(256);
        let (agent_tx, _) = broadcast::channel(64);
        let (switch_tx, switch_rx) = mpsc::unbounded_channel();
        let frame_requester = FrameRequester::new(agent_tx.clone());

        let (agent_cfg, llm) = build_agent_runtime(&config.providers.vlm);
        let stt_provider = build_stt_provider(&config.providers.stt);
        let tts_provider = build_tts_provider(&config.providers.tts);
        let search_provider = Arc::new(RwLock::new(build_search_provider(&config.providers.search)));
        let endpoint_clone = agent_cfg.endpoint.clone();
        let llm_clone = Arc::clone(&llm);
        let tools = build_default_registry(
            state.clone(),
            store.clone(),
            switch_tx,
            frame_requester.clone(),
            Arc::clone(&search_provider),
        );
        let mut agent_session = AgentSession::new(agent_cfg, llm, tools);
        agent_session.restore_context(active_llm_messages, active_summaries.into_memory_store());
        let steering_tx = agent_session.steering_handle();

        Ok(Arc::new(Self {
            store,
            models,
            config: RwLock::new(config),
            state,
            ui_tx,
            agent_tx,
            stt: RwLock::new(stt_provider),
            tts: RwLock::new(tts_provider),
            search: search_provider,
            frame_requester,
            llm_runtime: RwLock::new((endpoint_clone, llm_clone)),
            proactive_gate: Mutex::new(ProactiveGateState::default()),
            session: Mutex::new(agent_session),
            steering_tx,
            switch_rx: Mutex::new(switch_rx),
            active_cancel: Mutex::new(None),
        }))
    }

    pub async fn snapshot(&self) -> CompanionState {
        self.state.read().await.clone()
    }

    pub async fn redacted_config(&self) -> RedactedAppConfig {
        self.config.read().await.redacted()
    }

    /// 持久化并热重载 Provider 配置：
    /// - `api_key: None` 表示未修改，保留 SQLite 中原 Key；
    /// - `api_key: Some("")` 表示显式清空，回退使用环境变量；
    /// - `api_key: Some("sk-...")` 表示更新为新 Key 并落盘 SQLite。
    pub async fn reload_providers(
        &self,
        mut incoming: ProvidersConfig,
    ) -> Result<RedactedProvidersConfig> {
        let merged = {
            let mut cfg = self.config.write().await;
            incoming.vlm.api_key = merge_optional_secret(
                cfg.providers.vlm.api_key.clone(),
                incoming.vlm.api_key,
            );
            incoming.stt.api_key = merge_optional_secret(
                cfg.providers.stt.api_key.clone(),
                incoming.stt.api_key,
            );
            incoming.tts.api_key = merge_optional_secret(
                cfg.providers.tts.api_key.clone(),
                incoming.tts.api_key,
            );
            incoming.search.api_key = merge_optional_secret(
                cfg.providers.search.api_key.clone(),
                incoming.search.api_key,
            );
            if incoming
                .stt
                .model_dir
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty)
            {
                incoming.stt.model_dir = cfg.providers.stt.model_dir.clone().or_else(|| {
                    Some(
                        self.models
                            .default_dir_for_kind("stt")
                            .to_string_lossy()
                            .to_string(),
                    )
                });
            }
            if incoming
                .tts
                .model_dir
                .as_deref()
                .map(str::trim)
                .is_none_or(str::is_empty)
            {
                incoming.tts.model_dir = cfg.providers.tts.model_dir.clone().or_else(|| {
                    Some(
                        self.models
                            .default_dir_for_kind("tts")
                            .to_string_lossy()
                            .to_string(),
                    )
                });
            }
            cfg.providers = incoming;
            cfg.providers.clone()
        };

        self.store.set_setting_json(SETTING_PROVIDERS, &merged)?;

        let (agent_cfg, llm) = build_agent_runtime(&merged.vlm);
        let new_stt = build_stt_provider(&merged.stt);
        let new_tts = build_tts_provider(&merged.tts);
        let new_search = build_search_provider(&merged.search);
        {
            *self.stt.write().await = new_stt;
            *self.tts.write().await = new_tts;
            *self.search.write().await = new_search;
        }
        {
            let mut rt = self.llm_runtime.write().await;
            *rt = (agent_cfg.endpoint.clone(), Arc::clone(&llm));
        }
        {
            let mut session = self.session.lock().await;
            session.config.endpoint = agent_cfg.endpoint;
            session.config.compaction = agent_cfg.compaction;
            session.set_llm_client(llm);
        }

        Ok(self.config.read().await.redacted().providers)
    }

    /// 本地模型下载完成或删除后，立即热重载对应的 STT / TTS Provider
    pub async fn reload_local_voice_provider(&self, kind: &str, model_dir: Option<std::path::PathBuf>) {
        let providers = {
            let mut cfg = self.config.write().await;
            if let Some(dir) = model_dir {
                let dir_str = dir.to_string_lossy().to_string();
                match kind {
                    "stt" => cfg.providers.stt.model_dir = Some(dir_str),
                    "tts" => cfg.providers.tts.model_dir = Some(dir_str),
                    _ => {}
                }
            }
            cfg.providers.clone()
        };
        let _ = self.store.set_setting_json(SETTING_PROVIDERS, &providers);
        match kind {
            "stt" => {
                let new_stt = build_stt_provider(&providers.stt);
                *self.stt.write().await = new_stt;
            }
            "tts" => {
                let new_tts = build_tts_provider(&providers.tts);
                *self.tts.write().await = new_tts;
            }
            _ => {}
        }
    }

    pub async fn upsert_game(
        &self,
        id: &str,
        display_name: Option<String>,
        notes: Option<String>,
    ) -> Result<GameProfile> {
        let profile = self.store.upsert_game(id, display_name, notes)?;
        let games = self.store.list_games()?;
        {
            let mut st = self.state.write().await;
            st.games = games.clone();
            if st.active_game.id == profile.id {
                st.active_game = profile.clone();
            }
        }
        let _ = self.ui_tx.send(UiEvent::GamesUpdated { games });
        Ok(profile)
    }

    pub async fn delete_game(&self, id: &str) -> Result<bool> {
        let deleted = self.store.delete_game(id)?;
        if deleted {
            let need_switch = self.state.read().await.active_game.id == id;
            let games = self.store.list_games()?;
            {
                let mut st = self.state.write().await;
                st.games = games.clone();
            }
            let _ = self.ui_tx.send(UiEvent::GamesUpdated { games });
            if need_switch {
                let _ = self.switch_active_game(DEFAULT_GAME_ID, None).await;
            }
        }
        Ok(deleted)
    }

    pub async fn switch_active_game(
        &self,
        game_id: &str,
        ai_display_name: Option<String>,
    ) -> Result<GameProfile> {
        let profile = if let Some(name) = ai_display_name {
            self.store.set_game_display_name(game_id, Some(name))?
        } else {
            let existing = self
                .store
                .get_game(game_id)?
                .ok_or_else(|| anyhow::anyhow!("game '{game_id}' not found"))?;
            self.store.touch_game(&existing.id)?;
            self.store.get_game(&existing.id)?.unwrap_or(existing)
        };

        let games = self.store.list_games()?;
        let session_info = self.store.get_or_create_active_session(&profile.id)?;
        let active_llm_messages = self.store.load_active_llm_messages(&session_info.id)?;
        let recent_messages = self
            .store
            .load_recent_ui_messages(&session_info.id, MAX_UI_MESSAGES)?;
        let active_summaries = self.store.load_active_summaries(&profile.id)?;

        {
            let mut agent_session = self.session.lock().await;
            agent_session
                .restore_context(active_llm_messages, active_summaries.clone().into_memory_store());
        }

        let snapshot = {
            let mut st = self.state.write().await;
            st.active_game = profile.clone();
            st.games = games;
            st.active_session_id = Some(session_info.id.clone());
            st.session_input_tokens = session_info.input_tokens;
            st.session_output_tokens = session_info.output_tokens;
            st.game_overview = active_summaries.game_overview;
            st.recent_summaries = active_summaries.recent_l1;
            st.recent_messages = recent_messages;
            st.clone()
        };

        self.persist_prefs().await;
        let _ = self.ui_tx.send(UiEvent::StateSnapshot { state: snapshot });
        Ok(profile)
    }

    pub fn list_games(&self) -> Result<Vec<GameProfile>> {
        self.store.list_games()
    }

    pub fn list_sessions(&self, limit: usize) -> Result<Vec<SessionInfo>> {
        self.store.list_sessions(limit)
    }

    pub async fn list_active_summaries(&self) -> Result<(Option<String>, Vec<SummaryEntry>)> {
        let game_id = self.state.read().await.active_game.id.clone();
        let active = self.store.load_active_summaries(&game_id)?;
        Ok((active.game_overview, active.recent_l1))
    }

    pub async fn update_vision_status(&self, metrics: VisionMetrics) {
        {
            let mut state = self.state.write().await;
            state.vision = Some(metrics.clone());
        }
        let _ = self.ui_tx.send(UiEvent::VisionStatusUpdated { metrics });
    }

    pub async fn resolve_highres_frame(&self, request_id: &str, result: HighResFrameResult) {
        self.frame_requester.resolve(request_id, result).await;
    }

    pub async fn update_ptt_config(&self, ptt: PttConfig) -> Result<PttConfig> {
        self.store.set_setting_json(SETTING_PTT, &ptt)?;
        {
            let mut cfg = self.config.write().await;
            cfg.agent.ptt = ptt.clone();
        }
        {
            let mut st = self.state.write().await;
            st.ptt_config = ptt.clone();
        }
        let _ = self
            .agent_tx
            .send(ServerToAgent::UpdatePttConfig { ptt: ptt.clone() });
        let _ = self
            .ui_tx
            .send(UiEvent::PttConfigUpdated { ptt: ptt.clone() });
        Ok(ptt)
    }

    pub async fn handle_ptt_state(&self, active: bool, trigger_label: String) {
        if active {
            self.proactive_gate.lock().await.record_user_interaction();
        }
        let next_fsm = if active {
            FsmState::Listening
        } else {
            FsmState::Observing
        };
        {
            let mut st = self.state.write().await;
            st.ptt_active = active;
            st.fsm_state = next_fsm;
        }
        let _ = self.ui_tx.send(UiEvent::PttStateUpdated {
            active,
            trigger_label,
        });
        let _ = self.ui_tx.send(UiEvent::FsmChanged { fsm_state: next_fsm });
    }

    pub async fn handle_hotkey_captured(&self, target: String, binding: HotkeyBinding) {
        let mut current = self.state.read().await.ptt_config.clone();
        if target == "gamepad" {
            current.gamepad_button = Some(binding.clone());
        } else {
            current.keyboard_key = Some(binding.clone());
        }
        let _ = self.update_ptt_config(current).await;
        let _ = self
            .ui_tx
            .send(UiEvent::HotkeyCaptured { target, binding });
    }

    pub async fn handle_audio_input_devices(
        &self,
        devices: Vec<AudioInputDevice>,
        _reported_selected: Option<String>,
    ) {
        let selected = {
            let mut st = self.state.write().await;
            st.audio_input_devices = devices.clone();
            st.selected_audio_input.clone()
        };
        let _ = self.ui_tx.send(UiEvent::AudioInputDevicesUpdated {
            devices,
            selected_device: selected,
        });
    }

    pub async fn set_agent_connected(&self, connected: bool) {
        let (ptt_to_sync, vad_to_sync, audio_input_to_sync) = {
            let mut state = self.state.write().await;
            state.agent_connected = connected;
            state.fsm_state = if connected {
                FsmState::Observing
            } else {
                FsmState::Idle
            };
            let snapshot = state.clone();
            let ptt = state.ptt_config.clone();
            let vad = state.vad_enabled;
            let audio_input = state.selected_audio_input.clone();
            drop(state);
            let _ = self.ui_tx.send(UiEvent::StateSnapshot { state: snapshot });
            (ptt, vad, audio_input)
        };
        if connected {
            let _ = self
                .agent_tx
                .send(ServerToAgent::UpdatePttConfig { ptt: ptt_to_sync });
            let _ = self
                .agent_tx
                .send(ServerToAgent::SetVadEnabled { enabled: vad_to_sync });
            if audio_input_to_sync.is_some() {
                let _ = self.agent_tx.send(ServerToAgent::SetAudioInputDevice {
                    device_id: audio_input_to_sync,
                });
            }
        }
    }

    /// 处理来自 Agent 麦克风（自定义 PTT 或常开麦 VAD）的完整人声切片：STT 转写 -> 带图进大脑回复 -> 流式 TTS 播报
    pub async fn handle_user_speech_audio(
        self: &Arc<Self>,
        sample_rate: u32,
        source: String,
        pcm16_b64: String,
        frames_b64: Vec<String>,
        input_summary: Option<InputWindowSummary>,
    ) {
        let Ok(pcm16) = decode_pcm16_b64(&pcm16_b64) else {
            tracing::warn!("invalid pcm16_b64 in UserSpeechAudio");
            return;
        };
        if pcm16.is_empty() {
            return;
        }

        let stt = self.stt.read().await.clone();
        match stt.transcribe(sample_rate, &pcm16).await {
            Ok(res) => {
                let text = res.text.trim().to_string();
                if text.is_empty() {
                    tracing::debug!(provider = stt.name(), %source, "STT returned empty transcription");
                    return;
                }
                tracing::info!(
                    provider = stt.name(),
                    %source,
                    emotion = ?res.emotion,
                    %text,
                    "transcribed user speech"
                );
                self.proactive_gate.lock().await.record_user_interaction();

                let enriched = match res.emotion {
                    Some(em) => format!("[语音情绪: {em}] {text}"),
                    None => text.clone(),
                };
                let is_busy = self.active_cancel.lock().await.is_some();
                if is_busy {
                    let _ = self.steering_tx.send(enriched);
                    self.append_ui_only_message("user", format!("[语音插话] {text}"), None)
                        .await;
                    return;
                }

                self.append_ui_only_message("user", format!("🎤 {text}"), None)
                    .await;
                let ctx = Arc::clone(self);
                tokio::spawn(async move {
                    ctx.run_observation(frames_b64, Some(enriched), input_summary)
                        .await;
                });
            }
            Err(err) => {
                tracing::error!(error = %err, provider = stt.name(), "STT transcription failed");
                let _ = self.ui_tx.send(UiEvent::Error {
                    message: format!("语音识别失败 ({}): {err}", stt.name()),
                });
            }
        }
    }

    pub async fn handle_ui_command(self: &Arc<Self>, cmd: UiCommand) {
        match cmd {
            UiCommand::SetMuted { muted } => {
                let chattiness = {
                    let mut state = self.state.write().await;
                    state.muted = muted;
                    state.chattiness
                };
                self.persist_prefs().await;
                let _ = self
                    .agent_tx
                    .send(ServerToAgent::UpdateAgentSettings { muted, chattiness });
                let snapshot = self.snapshot().await;
                let _ = self.ui_tx.send(UiEvent::StateSnapshot { state: snapshot });
            }
            UiCommand::SetChattiness { chattiness } => {
                let muted = {
                    let mut state = self.state.write().await;
                    state.chattiness = chattiness;
                    state.muted
                };
                self.persist_prefs().await;
                let _ = self
                    .agent_tx
                    .send(ServerToAgent::UpdateAgentSettings { muted, chattiness });
                let snapshot = self.snapshot().await;
                let _ = self.ui_tx.send(UiEvent::StateSnapshot { state: snapshot });
            }
            UiCommand::SetCaptureEnabled { enabled } => {
                let _ = self
                    .agent_tx
                    .send(ServerToAgent::SetCaptureEnabled { enabled });
            }
            UiCommand::SetVadEnabled { enabled } => {
                {
                    let mut st = self.state.write().await;
                    st.vad_enabled = enabled;
                }
                let _ = self
                    .agent_tx
                    .send(ServerToAgent::SetVadEnabled { enabled });
                let snapshot = self.snapshot().await;
                let _ = self.ui_tx.send(UiEvent::StateSnapshot { state: snapshot });
            }
            UiCommand::UpdatePttConfig { ptt } => {
                if let Err(err) = self.update_ptt_config(ptt).await {
                    let _ = self.ui_tx.send(UiEvent::Error {
                        message: format!("保存快捷键失败: {err}"),
                    });
                }
            }
            UiCommand::StartHotkeyCapture { target } => {
                let _ = self
                    .agent_tx
                    .send(ServerToAgent::StartHotkeyCapture { target });
            }
            UiCommand::BindWaylandShortcut => {
                let _ = self.agent_tx.send(ServerToAgent::BindWaylandShortcut);
            }
            UiCommand::SetPrivilegedInputEnabled { enabled } => {
                let _ = self
                    .agent_tx
                    .send(ServerToAgent::SetPrivilegedInputEnabled { enabled });
            }
            UiCommand::SetAudioInputDevice { device_id } => {
                let normalized = device_id
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let devices = {
                    let mut st = self.state.write().await;
                    st.selected_audio_input = normalized.clone();
                    st.audio_input_devices.clone()
                };
                self.persist_prefs().await;
                let _ = self.agent_tx.send(ServerToAgent::SetAudioInputDevice {
                    device_id: normalized.clone(),
                });
                let _ = self.ui_tx.send(UiEvent::AudioInputDevicesUpdated {
                    devices,
                    selected_device: normalized,
                });
            }
            UiCommand::RefreshAudioInputDevices => {
                let _ = self.agent_tx.send(ServerToAgent::RefreshAudioInputDevices);
            }
            UiCommand::SwitchGame { game_id } => {
                if let Err(err) = self.switch_active_game(&game_id, None).await {
                    let _ = self.ui_tx.send(UiEvent::Error {
                        message: format!("切换游戏失败: {err}"),
                    });
                }
            }
            UiCommand::Interrupt => {
                self.cancel_active_turn().await;
            }
            UiCommand::SendTextMessage { text } => {
                let trimmed = text.trim().to_string();
                if trimmed.is_empty() {
                    return;
                }
                self.proactive_gate.lock().await.record_user_interaction();

                let is_busy = self.active_cancel.lock().await.is_some();
                if is_busy {
                    let _ = self.steering_tx.send(trimmed.clone());
                    self.append_ui_only_message("user", format!("[插话] {trimmed}"), None)
                        .await;
                    return;
                }

                self.append_ui_only_message("user", trimmed.clone(), None).await;
                let ctx = Arc::clone(self);
                tokio::spawn(async move {
                    // 若当前正在看屏，自动拉取 1 帧 1080p 清晰截图附带进玩家提问（1.5s 超时自动降级纯文字）
                    let capturing = ctx
                        .state
                        .read()
                        .await
                        .vision
                        .as_ref()
                        .is_some_and(|v| v.capturing);
                    let mut frames = Vec::new();
                    let mut input_summary = None;
                    if capturing {
                        if let Ok(res) = ctx
                            .frame_requester
                            .request_frame(CropRegion::Full, 1920, Duration::from_millis(1500))
                            .await
                        {
                            if let Some(b64) = res.frame_b64 {
                                frames.push(b64);
                            }
                            input_summary = res.input_summary;
                        }
                    }
                    ctx.run_observation(frames, Some(trimmed), input_summary).await;
                });
            }
            UiCommand::TriggerObservation => {
                if self.active_cancel.lock().await.is_some() {
                    return;
                }
                let ctx = Arc::clone(self);
                tokio::spawn(async move {
                    let capturing = ctx
                        .state
                        .read()
                        .await
                        .vision
                        .as_ref()
                        .is_some_and(|v| v.capturing);
                    let mut frames = Vec::new();
                    let mut input_summary = None;
                    if capturing {
                        if let Ok(res) = ctx
                            .frame_requester
                            .request_frame(CropRegion::Full, 1280, Duration::from_millis(1500))
                            .await
                        {
                            if let Some(b64) = res.frame_b64 {
                                frames.push(b64);
                            }
                            input_summary = res.input_summary;
                        }
                    }
                    ctx.run_observation(frames, None, input_summary).await;
                });
            }
        }
    }

    pub async fn cancel_active_turn(&self) {
        if let Some(token) = self.active_cancel.lock().await.take() {
            token.cancel();
        }
        let turn_id = {
            let mut state = self.state.write().await;
            state.turn_id += 1;
            state.fsm_state = FsmState::Observing;
            state.turn_id
        };
        let _ = self
            .agent_tx
            .send(ServerToAgent::CancelPlayback { turn_id });
        let _ = self.ui_tx.send(UiEvent::FsmChanged {
            fsm_state: FsmState::Observing,
        });
    }

    /// 处理来自边缘 Agent 的自动视觉/输入融合触发（严格走 Silence-First + 冷落退避 + 防剧透）
    pub async fn handle_proactive_trigger(
        &self,
        reason: String,
        context_hint: String,
        input_summary: Option<InputWindowSummary>,
        frames_b64: Vec<String>,
    ) {
        if frames_b64.is_empty() || self.active_cancel.lock().await.is_some() {
            return;
        }

        let (muted, chattiness, game, session_id) = {
            let st = self.state.read().await;
            (
                st.muted,
                st.chattiness,
                st.active_game.clone(),
                st.active_session_id.clone(),
            )
        };

        let now = Instant::now();
        let (allowed, recent_silent) = {
            let gate = self.proactive_gate.lock().await;
            (
                gate.can_fire(now, chattiness, muted),
                gate.recent_silent_notes().join(" → "),
            )
        };
        if !allowed {
            tracing::debug!(%reason, "proactive trigger suppressed by cooldown/backoff or mute");
            return;
        }

        let (endpoint, llm) = self.llm_runtime.read().await.clone();
        let active_summaries = self.store.load_active_summaries(&game.id).ok();

        let mut sys = format!(
            "你是坐在玩家旁边的 AI 游戏陪玩助手。现在是后台自动观察触发，请执行严格的 Silence-First（默认保持安静）门控。\n\
             规则：\n\
             1. 仅输出一个 JSON 对象，不要输出任何额外解释：\n\
             {{\"scene\":\"combat|cutscene|menu|exploration|death|victory|puzzle|idle\",\"should_speak\":false,\"event_note\":\"15字以内客观状态\",\"utterance\":null}}\n\
             2. 若画面正在激战(combat)、播放剧情/对话台词(cutscene)、或只是普通跑图/整理背包，必须设 should_speak=false。\n\
             3. 仅当出现明显值得朋友自然搭话的节点（刚暴毙、过关、新大场景、连续卡关纠结），才设 should_speak=true，且 utterance 控制在 1-2 句纯口语共情吐槽（善用“哎哟、哈哈、嘶、稳了”等自然语气词，严禁任何 Emoji / 颜文字 / Markdown / 括号旁白）。\n\
             4. 严禁主动剧透剧情或长篇背攻略教玩家怎么玩；如怀疑卡关，最多轻问一句“要不要帮你瞄一眼攻略？”。\n\
             当前游戏：{} (id={}) | 话痨档位：{:?}",
            game.effective_name(),
            game.id,
            chattiness
        );
        if let Some(ref sums) = active_summaries {
            if let Some(ref ov) = sums.game_overview {
                sys.push_str(&format!("\n游戏总览：{ov}"));
            }
        }
        if !recent_silent.is_empty() {
            sys.push_str(&format!("\n刚刚静默观察记录：{recent_silent}"));
        }

        let mut parts = Vec::new();
        for (i, b64) in frames_b64.iter().enumerate() {
            parts.push(ContentPart::Image {
                mime_type: "image/jpeg".to_string(),
                data_b64: b64.clone(),
                label: Some(format!("trigger_frame_{i}")),
            });
        }
        let input_block = input_summary
            .as_ref()
            .map(InputWindowSummary::format_for_llm)
            .unwrap_or_else(|| "[近10秒操作统计] 暂无输入设备数据（纯视觉模式）".to_string());
        parts.push(ContentPart::Text {
            text: format!(
                "触发原因：{reason}\n物理节奏摘要：{context_hint}\n{input_block}\n请结合以上截图与操作统计，按 JSON 格式判断此刻是否需要开口。"
            ),
        });

        let req = LlmRequest {
            system: Some(sys),
            messages: vec![Message::user_parts(parts)],
            tools: Vec::new(),
            temperature: Some(0.3),
            max_tokens: Some(220),
        };

        let Ok(mut stream) = llm.stream_chat(&endpoint, req).await else {
            return;
        };

        let mut raw = String::new();
        let mut usage_in = 0u64;
        let mut usage_out = 0u64;
        while let Some(item) = stream.next().await {
            match item {
                Ok(LlmStreamEvent::TextDelta(d)) => raw.push_str(&d),
                Ok(LlmStreamEvent::Usage(u)) => {
                    usage_in += u.input_tokens as u64;
                    usage_out += u.output_tokens as u64;
                }
                _ => {}
            }
        }

        if let Some(sid) = session_id.as_deref() {
            if usage_in > 0 || usage_out > 0 {
                if let Ok((in_t, out_t)) = self.store.add_session_tokens(sid, usage_in, usage_out) {
                    let mut st = self.state.write().await;
                    st.session_input_tokens = in_t;
                    st.session_output_tokens = out_t;
                }
            }
        }

        let decision = parse_proactive_decision(&raw);
        if decision.should_speak {
            if let Some(raw_utterance) = decision.utterance {
                let utterance = strip_emojis(&raw_utterance).trim().to_string();
                if utterance.is_empty() {
                    return;
                }
                self.proactive_gate.lock().await.record_proactive_spoke(now);
                let turn_id = {
                    let mut st = self.state.write().await;
                    st.turn_id += 1;
                    st.turn_id
                };
                if let Some(sid) = session_id.as_deref() {
                    let _ = self.store.append_message(
                        sid,
                        None,
                        &Message::assistant_text(utterance.clone()),
                        None,
                    );
                }
                self.append_ui_only_message("assistant", utterance.clone(), None)
                    .await;
                let tts = self.tts.read().await.clone();
                let agent_tx = self.agent_tx.clone();
                tokio::spawn(async move {
                    synthesize_and_stream_sentence(&tts, &agent_tx, turn_id, &utterance, true).await;
                });
            }
        } else if !decision.event_note.is_empty() {
            let flush = self
                .proactive_gate
                .lock()
                .await
                .record_silent_note(&decision.event_note);
            if let Some(batch_summary) = flush {
                let _ = self.store.append_summary(
                    None,
                    &game.id,
                    session_id.as_deref(),
                    1,
                    &batch_summary,
                    6,
                );
                if let Ok(active) = self.store.load_active_summaries(&game.id) {
                    {
                        let mut st = self.state.write().await;
                        st.game_overview = active.game_overview.clone();
                        st.recent_summaries = active.recent_l1.clone();
                    }
                    let _ = self.ui_tx.send(UiEvent::SummariesUpdated {
                        game_overview: active.game_overview,
                        recent_summaries: active.recent_l1,
                    });
                }
            }
        }
    }

    pub async fn run_observation(
        &self,
        frames_b64: Vec<String>,
        user_text: Option<String>,
        input_summary: Option<InputWindowSummary>,
    ) {
        self.set_fsm(FsmState::Thinking).await;

        let cancel = CancellationToken::new();
        {
            let mut guard = self.active_cancel.lock().await;
            if let Some(prev) = guard.replace(cancel.clone()) {
                prev.cancel();
            }
        }

        let (game, games, chattiness, session_id) = {
            let state = self.state.read().await;
            (
                state.active_game.clone(),
                state.games.clone(),
                state.chattiness,
                state.active_session_id.clone(),
            )
        };
        let session_id = match session_id {
            Some(id) => id,
            None => match self.store.get_or_create_active_session(&game.id) {
                Ok(s) => s.id,
                Err(err) => {
                    tracing::error!(error = %err, "failed to open active session");
                    self.set_fsm(FsmState::Observing).await;
                    return;
                }
            },
        };

        let extra_ctx = build_extra_system_context(&game, &games, chattiness);
        let user_msg = build_user_message(&frames_b64, user_text.as_deref(), input_summary.as_ref());

        // 原始用户日志先落盘 SQLite（内部自动剥离图片 Base64）
        if let Err(err) = self.store.append_message(&session_id, None, &user_msg, None) {
            tracing::warn!(error = %err, "failed to persist user message");
        }

        let assistant_msg_id = Uuid::new_v4().to_string();
        let speech_turn_id = {
            let mut st = self.state.write().await;
            st.turn_id += 1;
            st.turn_id
        };
        let (evt_tx, mut evt_rx) = mpsc::channel::<AgentEvent>(64);
        let (tts_tx, mut tts_rx) = mpsc::channel::<String>(32);

        // 独立按序句级 TTS 合成推送任务：VLM 吐完第一句标点即秒合成发给 Agent 播放，cancel 时立刻中止
        let tts_provider = self.tts.read().await.clone();
        let agent_tx_for_tts = self.agent_tx.clone();
        let cancel_for_tts = cancel.clone();
        let tts_worker = tokio::spawn(async move {
            while let Some(sentence) = tts_rx.recv().await {
                if cancel_for_tts.is_cancelled() {
                    break;
                }
                synthesize_and_stream_sentence(
                    &tts_provider,
                    &agent_tx_for_tts,
                    speech_turn_id,
                    &sentence,
                    false,
                )
                .await;
            }
        });

        let ui_tx = self.ui_tx.clone();
        let state_ref = self.state.clone();
        let store_ref = self.store.clone();
        let game_id_for_events = game.id.clone();
        let session_id_for_events = session_id.clone();
        let msg_id_for_stream = assistant_msg_id.clone();

        let forward_task = tokio::spawn(async move {
            let mut started_msg = false;
            let mut full_text = String::new();
            let mut splitter = SentenceSplitter::new();

            while let Some(evt) = evt_rx.recv().await {
                match evt {
                    AgentEvent::TextDelta { delta, .. } => {
                        let clean_delta = strip_emojis(&delta);
                        if clean_delta.is_empty() {
                            continue;
                        }
                        if !started_msg {
                            started_msg = true;
                            let _ = ui_tx.send(UiEvent::FsmChanged {
                                fsm_state: FsmState::Speaking,
                            });
                            let msg = ChatMessage {
                                id: msg_id_for_stream.clone(),
                                role: "assistant".to_string(),
                                text: String::new(),
                                timestamp: Utc::now(),
                                guide_markdown: None,
                            };
                            {
                                let mut st = state_ref.write().await;
                                st.fsm_state = FsmState::Speaking;
                                st.recent_messages.push(msg.clone());
                                if st.recent_messages.len() > MAX_UI_MESSAGES {
                                    let overflow = st.recent_messages.len() - MAX_UI_MESSAGES;
                                    st.recent_messages.drain(0..overflow);
                                }
                            }
                            let _ = ui_tx.send(UiEvent::MessageAdded { message: msg });
                        }
                        for sentence in splitter.push_delta(&clean_delta) {
                            let _ = tts_tx.try_send(sentence);
                        }
                        full_text.push_str(&clean_delta);
                        {
                            let mut st = state_ref.write().await;
                            if let Some(last) = st
                                .recent_messages
                                .iter_mut()
                                .rev()
                                .find(|m| m.id == msg_id_for_stream)
                            {
                                last.text.push_str(&clean_delta);
                            }
                        }
                        let _ = ui_tx.send(UiEvent::MessageDelta {
                            id: msg_id_for_stream.clone(),
                            delta: clean_delta,
                        });
                    }
                    AgentEvent::TurnCompleted { .. } => {
                        if let Some(tail) = splitter.finish() {
                            let _ = tts_tx.try_send(tail);
                        }
                    }
                    AgentEvent::ToolCallStarted {
                        name, arguments, ..
                    } => {
                        let _ = ui_tx.send(UiEvent::ToolCallStarted { name, arguments });
                    }
                    AgentEvent::ToolCallFinished {
                        name,
                        summary,
                        is_error,
                        ..
                    } => {
                        let _ = ui_tx.send(UiEvent::ToolCallFinished {
                            name,
                            summary,
                            is_error,
                        });
                    }
                    AgentEvent::ContextCompacted {
                        removed_messages,
                        summary_id,
                        summary,
                    } => {
                        let _ = store_ref.mark_oldest_active_messages_compacted(
                            &session_id_for_events,
                            removed_messages,
                        );
                        let _ = store_ref.append_summary(
                            Some(&summary_id),
                            &game_id_for_events,
                            Some(&session_id_for_events),
                            1,
                            &summary,
                            removed_messages as u32,
                        );
                        if let Ok(active) = store_ref.load_active_summaries(&game_id_for_events) {
                            {
                                let mut st = state_ref.write().await;
                                st.game_overview = active.game_overview.clone();
                                st.recent_summaries = active.recent_l1.clone();
                            }
                            let _ = ui_tx.send(UiEvent::SummariesUpdated {
                                game_overview: active.game_overview,
                                recent_summaries: active.recent_l1,
                            });
                        }
                        let _ = ui_tx.send(UiEvent::ContextCompacted {
                            removed_messages,
                            summary,
                        });
                    }
                    AgentEvent::SummariesRolledUp {
                        consumed_l1_ids,
                        new_overview,
                    } => {
                        let _ = store_ref.replace_with_rollup_l2(
                            &game_id_for_events,
                            &new_overview,
                            &consumed_l1_ids,
                        );
                        if let Ok(active) = store_ref.load_active_summaries(&game_id_for_events) {
                            {
                                let mut st = state_ref.write().await;
                                st.game_overview = active.game_overview.clone();
                                st.recent_summaries = active.recent_l1.clone();
                            }
                            let _ = ui_tx.send(UiEvent::SummariesUpdated {
                                game_overview: active.game_overview,
                                recent_summaries: active.recent_l1,
                            });
                        }
                    }
                    _ => {}
                }
            }
            full_text
        });

        let turn_res = {
            let mut session = self.session.lock().await;
            session
                .run_turn(user_msg, Some(&extra_ctx), cancel.clone(), &evt_tx)
                .await
        };
        drop(evt_tx);
        let streamed_text = forward_task.await.unwrap_or_default();
        let _ = tts_worker.await;

        {
            let mut guard = self.active_cancel.lock().await;
            *guard = None;
        }

        match turn_res {
            Ok(outcome) => {
                let text_to_save = if !outcome.final_text.trim().is_empty() {
                    outcome.final_text.clone()
                } else {
                    streamed_text
                };
                if !text_to_save.trim().is_empty() {
                    let stored_text = if outcome.cancelled {
                        format!("{text_to_save} [已被玩家打断]")
                    } else {
                        text_to_save
                    };
                    let _ = self.store.append_message(
                        &session_id,
                        Some(&assistant_msg_id),
                        &Message::assistant_text(stored_text),
                        None,
                    );
                }

                if outcome.usage.input_tokens > 0 || outcome.usage.output_tokens > 0 {
                    if let Ok((in_total, out_total)) = self.store.add_session_tokens(
                        &session_id,
                        outcome.usage.input_tokens as u64,
                        outcome.usage.output_tokens as u64,
                    ) {
                        let mut st = self.state.write().await;
                        st.session_input_tokens = in_total;
                        st.session_output_tokens = out_total;
                    }
                }

                // 若工具（如 save_game_note）更新了摘要，刷新前端展示
                if let Ok(active) = self.store.load_active_summaries(&game.id) {
                    {
                        let mut st = self.state.write().await;
                        st.game_overview = active.game_overview.clone();
                        st.recent_summaries = active.recent_l1.clone();
                    }
                    let _ = self.ui_tx.send(UiEvent::SummariesUpdated {
                        game_overview: active.game_overview,
                        recent_summaries: active.recent_l1,
                    });
                }
            }
            Err(err) => {
                tracing::error!(error = %err, "agent turn failed");
                let _ = self.ui_tx.send(UiEvent::Error {
                    message: format!("Agent 调用失败: {err}"),
                });
            }
        }

        // 若本轮中 AI 调用了 switch_active_game，轮次结束后自动切换到目标游戏上下文
        let pending_switch = {
            let mut rx = self.switch_rx.lock().await;
            let mut latest = None;
            while let Ok(req) = rx.try_recv() {
                latest = Some(req);
            }
            latest
        };
        if let Some(req) = pending_switch {
            if let Err(err) = self
                .switch_active_game(&req.game_id, req.display_name)
                .await
            {
                tracing::warn!(error = %err, "failed to apply AI switch_active_game request");
            }
        }

        self.set_fsm(FsmState::Observing).await;
    }

    async fn persist_prefs(&self) {
        let prefs = {
            let st = self.state.read().await;
            PersistedPrefs {
                muted: st.muted,
                chattiness: st.chattiness,
                active_game_id: st.active_game.id.clone(),
                selected_audio_input: st.selected_audio_input.clone(),
            }
        };
        if let Err(err) = self.store.set_setting_json(SETTING_PREFS, &prefs) {
            tracing::warn!(error = %err, "failed to persist agent prefs");
        }
    }

    async fn set_fsm(&self, fsm_state: FsmState) {
        {
            let mut state = self.state.write().await;
            state.fsm_state = fsm_state;
        }
        let _ = self.ui_tx.send(UiEvent::FsmChanged { fsm_state });
    }

    async fn append_ui_only_message(&self, role: &str, text: String, guide_markdown: Option<String>) {
        let message = ChatMessage {
            id: Uuid::new_v4().to_string(),
            role: role.to_string(),
            text,
            timestamp: Utc::now(),
            guide_markdown,
        };
        {
            let mut state = self.state.write().await;
            state.recent_messages.push(message.clone());
            if state.recent_messages.len() > MAX_UI_MESSAGES {
                let overflow = state.recent_messages.len() - MAX_UI_MESSAGES;
                state.recent_messages.drain(0..overflow);
            }
        }
        let _ = self.ui_tx.send(UiEvent::MessageAdded { message });
    }
}

fn merge_optional_secret(existing: Option<String>, incoming: Option<String>) -> Option<String> {
    match incoming {
        None => existing,
        Some(s) if s.trim().is_empty() => None,
        Some(s) => Some(s.trim().to_string()),
    }
}

/// 将单句文本合成 PCM16 并按约 1 秒分片推送给 Agent 播放
async fn synthesize_and_stream_sentence(
    tts: &Arc<dyn TtsProvider>,
    agent_tx: &broadcast::Sender<ServerToAgent>,
    turn_id: u64,
    sentence: &str,
    is_final_sentence: bool,
) {
    match tts.synthesize(sentence).await {
        Ok(audio) if !audio.pcm16.is_empty() => {
            let chunk_samples = audio.sample_rate.max(8_000) as usize; // ~1 秒/片
            let total_chunks = audio.pcm16.len().div_ceil(chunk_samples);
            for (idx, chunk) in audio.pcm16.chunks(chunk_samples).enumerate() {
                let pcm16_b64 = encode_pcm16_b64(chunk);
                let _ = agent_tx.send(ServerToAgent::PlayAudioChunk {
                    turn_id,
                    sample_rate: audio.sample_rate,
                    pcm16_b64,
                    is_final: is_final_sentence && idx + 1 == total_chunks,
                });
            }
        }
        Ok(_) => {}
        Err(err) => {
            tracing::warn!(error = %err, provider = tts.name(), "TTS synthesis failed");
        }
    }
}

fn build_agent_runtime(vlm: &VlmConfig) -> (AgentConfig, Arc<dyn LlmClient>) {
    let endpoint = ModelEndpoint {
        model: vlm.model.clone(),
        adapter: vlm.adapter.clone(),
        base_url: vlm.base_url.clone(),
        api_key_env: vlm.api_key_env.clone(),
        api_key: vlm.api_key.clone(),
        reasoning_effort: vlm.reasoning_effort.clone(),
    };

    let compaction_endpoint = vlm.compaction_model.as_ref().map(|m| ModelEndpoint {
        model: m.clone(),
        adapter: vlm.adapter.clone(),
        base_url: vlm.base_url.clone(),
        api_key_env: vlm.api_key_env.clone(),
        api_key: vlm.api_key.clone(),
        reasoning_effort: vlm.reasoning_effort.clone(),
    });

    let cfg = AgentConfig {
        endpoint: endpoint.clone(),
        compaction: CompactionConfig {
            keep_recent_image_turns: vlm.keep_recent_image_turns,
            max_messages_before_compact: vlm.max_messages_before_compact,
            max_l1_summaries_before_rollup: vlm.max_l1_summaries_before_rollup,
            compaction_endpoint,
            ..CompactionConfig::default()
        },
        ..AgentConfig::default()
    };

    let has_real_credentials = endpoint.resolve_api_key().is_some() || endpoint.is_local_no_auth();
    let llm: Arc<dyn LlmClient> = if has_real_credentials {
        match GenAiClient::new() {
            Ok(client) => {
                tracing::info!(model = %endpoint.model, "using GenAiClient (live LLM)");
                Arc::new(client)
            }
            Err(err) => {
                tracing::warn!(error = %err, "failed to init GenAiClient, falling back to MockLlmClient");
                Arc::new(MockLlmClient::demo_fallback())
            }
        }
    } else {
        tracing::info!(
            model = %endpoint.model,
            api_key_env = ?endpoint.api_key_env,
            "no API key configured; running with MockLlmClient fallback"
        );
        Arc::new(MockLlmClient::demo_fallback())
    };

    (cfg, llm)
}

fn build_extra_system_context(
    active_game: &GameProfile,
    games: &[GameProfile],
    chattiness: Chattiness,
) -> String {
    let mut ctx = format!(
        "## 当前运行上下文\n- 当前活跃游戏 ID：{}\n- 当前展示名：{}\n- 话痨档位：{:?}",
        active_game.id,
        active_game.display_name.as_deref().unwrap_or("（尚未生成，如你从画面或对话认出了具体游戏可调用 switch_active_game 自动补充 display_name）"),
        chattiness
    );
    if !active_game.notes.trim().is_empty() {
        ctx.push_str(&format!("\n- 玩家备注：{}", active_game.notes));
    }

    if !games.is_empty() {
        ctx.push_str("\n\n## 玩家自建游戏库（如画面或对话明显切换到库中另一款游戏，请调用 switch_active_game 自动切换）\n");
        for g in games {
            let label = g.display_name.as_deref().unwrap_or("未命名");
            if g.notes.trim().is_empty() {
                ctx.push_str(&format!("- id=`{}` (展示名: {})\n", g.id, label));
            } else {
                ctx.push_str(&format!(
                    "- id=`{}` (展示名: {}, 备注: {})\n",
                    g.id, label, g.notes
                ));
            }
        }
    }
    ctx
}

fn build_user_message(
    frames_b64: &[String],
    user_text: Option<&str>,
    input_summary: Option<&InputWindowSummary>,
) -> Message {
    let mut parts = Vec::new();
    for (idx, frame) in frames_b64.iter().enumerate() {
        parts.push(ContentPart::Image {
            mime_type: "image/jpeg".to_string(),
            data_b64: frame.clone(),
            label: Some(format!("frame_{idx}")),
        });
    }
    let mut prompt = match user_text {
        Some(text) => text.to_string(),
        None => "这是一次主动画面观察触发：如果当前有值得聊的点，简短自然地聊 1-2 句；否则简短记录当前状态即可。".to_string(),
    };
    if let Some(summary) = input_summary.filter(|s| s.total_events() > 0) {
        prompt.push_str("\n\n");
        prompt.push_str(&summary.format_for_llm());
    }
    parts.push(ContentPart::Text { text: prompt });
    Message::user_parts(parts)
}
