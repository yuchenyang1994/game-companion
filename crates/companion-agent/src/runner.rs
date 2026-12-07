use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Utc;
use companion_protocol::{
    AgentConfig, AgentToServer, CropRegion, ServerToAgent, VisionConfig, VisionMetrics,
};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio::time::sleep;
use tokio_tungstenite::{connect_async, tungstenite::Message};
use uuid::Uuid;

use crate::audio::{
    AudioPlayer, MicEvent, VoiceRecorder, decode_pcm16_b64, encode_pcm16_b64,
    list_audio_input_devices, open_audio_player,
};
use crate::input::{InputMonitor, PttAction, start_input_monitor};
use crate::vision::{
    BufferedJpegFrame, FsmSettings, FusionTriggerFsm, VisionRingBuffer, analyze_tiny_frame,
    downsample_to_tiny_rgb, encode_rgb_region_jpeg_b64, open_frame_source,
};

struct VisionSharedState {
    ring: VisionRingBuffer,
    fsm: FusionTriggerFsm,
    metrics: VisionMetrics,
    capture_enabled: bool,
}

enum VisionControl {
    SetEnabled(bool),
}

/// 启动边缘 Agent：管理本机抓屏、零按键记录输入节奏、2x2 融合 FSM、本地播放打断，并与本机/PC/NAS Server 通信
pub async fn run_agent(config: AgentConfig) -> Result<()> {
    let agent_id = Uuid::new_v4().to_string();
    let player = open_audio_player();
    let (ptt_tx, mut ptt_rx) = mpsc::unbounded_channel::<PttAction>();
    let (mic_tx, mut mic_rx) = mpsc::unbounded_channel::<MicEvent>();
    let voice_recorder = Arc::new(VoiceRecorder::start(false, Arc::clone(&player), mic_tx));
    let input_monitor: Arc<dyn InputMonitor> = Arc::from(start_input_monitor(
        &config.input,
        config.ptt.clone(),
        ptt_tx,
    ));

    let max_buf_frames = (config.vision.buffer_seconds.max(4) * config.vision.signal_fps.max(1)) as usize;
    let shared = Arc::new(Mutex::new(VisionSharedState {
        ring: VisionRingBuffer::new(max_buf_frames),
        fsm: FusionTriggerFsm::new(FsmSettings {
            chattiness: config.chattiness,
            muted: false,
            idle_heartbeat_secs: config.vision.idle_heartbeat_secs as u64,
            afk_idle_secs: config.input.afk_idle_secs as f32,
        }),
        metrics: VisionMetrics {
            capturing: false,
            backend: config.vision.capture_backend.clone(),
            input: input_monitor.snapshot(),
            ..VisionMetrics::default()
        },
        capture_enabled: config.vision.auto_start_capture,
    }));

    let (out_tx, mut out_rx) = mpsc::channel::<AgentToServer>(64);
    let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel::<VisionControl>();

    // 转发自定义键盘/手柄 PTT 事件：按下立刻触发本机 Barge-in 打断 + 开始麦克风录音；松开自动结束录音并上送
    let out_for_ptt = out_tx.clone();
    let player_for_ptt = Arc::clone(&player);
    let recorder_for_ptt = Arc::clone(&voice_recorder);
    tokio::spawn(async move {
        while let Some(action) = ptt_rx.recv().await {
            match action {
                PttAction::StateChanged {
                    active,
                    trigger_label,
                } => {
                    if active {
                        let turn_id = player_for_ptt.current_turn_id();
                        let _ = player_for_ptt.cancel_turn(turn_id).await;
                        let _ = out_for_ptt.send(AgentToServer::BargeIn { turn_id }).await;
                    }
                    recorder_for_ptt.set_ptt_active(active);
                    let _ = out_for_ptt
                        .send(AgentToServer::PttStateChanged {
                            active,
                            trigger_label,
                        })
                        .await;
                }
                PttAction::Captured { target, binding } => {
                    let _ = out_for_ptt
                        .send(AgentToServer::HotkeyCaptured { target, binding })
                        .await;
                }
            }
        }
    });

    // 转发麦克风事件：VAD 开口立刻打断播放；完整人声切片连同当前 1080p 截图与 10s 操作统计发给 Server
    let out_for_mic = out_tx.clone();
    let player_for_mic = Arc::clone(&player);
    let shared_for_mic = Arc::clone(&shared);
    let input_for_mic = Arc::clone(&input_monitor);
    tokio::spawn(async move {
        while let Some(ev) = mic_rx.recv().await {
            match ev {
                MicEvent::VadSpeechStart => {
                    let turn_id = player_for_mic.current_turn_id();
                    let _ = player_for_mic.cancel_turn(turn_id).await;
                    let _ = out_for_mic.send(AgentToServer::BargeIn { turn_id }).await;
                }
                MicEvent::SpeechCaptured(clip) => {
                    let pcm16_b64 = encode_pcm16_b64(&clip.pcm16);
                    let input_summary = input_for_mic.snapshot().window_summary;
                    let frames_b64 = {
                        let guard = shared_for_mic.lock().unwrap();
                        if guard.capture_enabled {
                            // 语音提问默认发 960px 清晰图（视觉 token 仅为 1080p 的 1/4，大幅降首字延迟；
                            // 需读极小文字时由 Agent 按需调用 inspect_screen_region 拉局部高清图）
                            guard
                                .ring
                                .encode_latest_region(&CropRegion::Full, 960, 74)
                                .ok()
                                .map(|(b64, _, _)| vec![b64])
                                .unwrap_or_default()
                        } else {
                            Vec::new()
                        }
                    };
                    tracing::info!(
                        source = %clip.source,
                        samples = clip.pcm16.len(),
                        frames = frames_b64.len(),
                        "sending captured user speech to server"
                    );
                    let _ = out_for_mic
                        .send(AgentToServer::UserSpeechAudio {
                            sample_rate: clip.sample_rate,
                            source: clip.source,
                            pcm16_b64,
                            frames_b64,
                            input_summary,
                        })
                        .await;
                }
            }
        }
    });

    if config.vision.auto_start_capture {
        let _ = ctrl_tx.send(VisionControl::SetEnabled(true));
    }

    // 独立后台视觉与输入融合采集循环
    let vision_cfg = config.vision.clone();
    let shared_for_vision = Arc::clone(&shared);
    let out_for_vision = out_tx.clone();
    let input_for_vision = Arc::clone(&input_monitor);
    tokio::spawn(async move {
        run_vision_loop(
            vision_cfg,
            shared_for_vision,
            input_for_vision,
            ctrl_rx,
            out_for_vision,
        )
        .await;
    });

    // 主 WebSocket 连接循环（自动重连，支持本机一体化或 Steam Deck 瘦客户端连 PC/NAS）
    loop {
        tracing::info!(server_url = %config.server_url, "agent connecting to server");
        match connect_async(&config.server_url).await {
            Ok((ws_stream, _)) => {
                tracing::info!("agent connected to server");
                let (mut write, mut read) = ws_stream.split();

                let hello = AgentToServer::Hello {
                    agent_id: agent_id.clone(),
                    hostname: std::env::var("HOSTNAME").unwrap_or_else(|_| "linux-host".into()),
                    platform: std::env::consts::OS.to_string(),
                };
                if let Ok(payload) = serde_json::to_string(&hello) {
                    let _ = write.send(Message::Text(payload.into())).await;
                }

                // 连接建立后立即上报当前视觉与输入遥测状态
                let initial_metrics = {
                    let mut guard = shared.lock().unwrap();
                    guard.metrics.input = input_monitor.snapshot();
                    guard.metrics.clone()
                };
                if let Ok(payload) = serde_json::to_string(&AgentToServer::VisionStatus {
                    metrics: initial_metrics,
                }) {
                    let _ = write.send(Message::Text(payload.into())).await;
                }

                // 连接建立后同步本机可用麦克风列表
                let devices = list_audio_input_devices();
                if let Ok(payload) = serde_json::to_string(&AgentToServer::AudioInputDevices {
                    devices,
                    selected_device: voice_recorder.selected_device(),
                }) {
                    let _ = write.send(Message::Text(payload.into())).await;
                }

                let mut heartbeat = tokio::time::interval(Duration::from_secs(15));
                loop {
                    tokio::select! {
                        _ = heartbeat.tick() => {
                            let hb = AgentToServer::Heartbeat { timestamp: Utc::now() };
                            if let Ok(payload) = serde_json::to_string(&hb) {
                                if write.send(Message::Text(payload.into())).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Some(msg) = out_rx.recv() => {
                            if let Ok(payload) = serde_json::to_string(&msg) {
                                if write.send(Message::Text(payload.into())).await.is_err() {
                                    break;
                                }
                            }
                        }
                        incoming = read.next() => {
                            match incoming {
                                Some(Ok(Message::Text(text))) => {
                                    if let Ok(cmd) = serde_json::from_str::<ServerToAgent>(&text) {
                                        handle_server_cmd(
                                            cmd,
                                            &player,
                                            &voice_recorder,
                                            &shared,
                                            &input_monitor,
                                            &ctrl_tx,
                                            &out_tx,
                                        )
                                        .await;
                                    }
                                }
                                Some(Ok(Message::Close(_))) | None => {
                                    tracing::warn!("agent websocket closed");
                                    break;
                                }
                                Some(Err(err)) => {
                                    tracing::warn!(error = %err, "agent websocket error");
                                    break;
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "failed to connect to server, retrying in 3s");
            }
        }

        sleep(Duration::from_secs(3)).await;
    }
}

async fn handle_server_cmd(
    cmd: ServerToAgent,
    player: &Arc<dyn AudioPlayer>,
    voice_recorder: &Arc<VoiceRecorder>,
    shared: &Arc<Mutex<VisionSharedState>>,
    input_monitor: &Arc<dyn InputMonitor>,
    ctrl_tx: &mpsc::UnboundedSender<VisionControl>,
    out_tx: &mpsc::Sender<AgentToServer>,
) {
    match cmd {
        ServerToAgent::CancelPlayback { turn_id } => {
            let _ = player.cancel_turn(turn_id).await;
        }
        ServerToAgent::PlayAudioChunk {
            turn_id,
            sample_rate,
            pcm16_b64,
            ..
        } => {
            if let Ok(samples) = decode_pcm16_b64(&pcm16_b64) {
                if let Err(err) = player.enqueue_pcm16(turn_id, sample_rate, &samples).await {
                    tracing::warn!(error = %err, "failed to enqueue audio chunk");
                }
            }
        }
        ServerToAgent::SetCaptureEnabled { enabled } => {
            tracing::info!(enabled, "server toggled screen capture");
            let _ = ctrl_tx.send(VisionControl::SetEnabled(enabled));
        }
        ServerToAgent::SetVadEnabled { enabled } => {
            tracing::info!(enabled, "server toggled open-mic VAD");
            voice_recorder.set_vad_enabled(enabled);
        }
        ServerToAgent::RequestHighResFrame {
            request_id,
            region,
            max_width,
        } => {
            let shared_clone = Arc::clone(shared);
            let out_clone = out_tx.clone();
            let input_summary = input_monitor.snapshot().window_summary;
            tokio::task::spawn_blocking(move || {
                let res = {
                    let guard = shared_clone.lock().unwrap();
                    guard.ring.encode_latest_region(&region, max_width, 86)
                };
                let msg = match res {
                    Ok((b64, width, height)) => AgentToServer::HighResFrameResponse {
                        request_id,
                        frame_b64: Some(b64),
                        width,
                        height,
                        input_summary,
                        error: None,
                    },
                    Err(err) => AgentToServer::HighResFrameResponse {
                        request_id,
                        frame_b64: None,
                        width: 0,
                        height: 0,
                        input_summary,
                        error: Some(err.to_string()),
                    },
                };
                let _ = out_clone.blocking_send(msg);
            });
        }
        ServerToAgent::UpdateAgentSettings { muted, chattiness } => {
            let mut guard = shared.lock().unwrap();
            guard.fsm.settings.muted = muted;
            guard.fsm.settings.chattiness = chattiness;
            tracing::info!(muted, ?chattiness, "agent FSM settings updated");
        }
        ServerToAgent::UpdatePttConfig { ptt } => {
            input_monitor.update_ptt_config(ptt);
            tracing::info!("agent custom PTT hotkey config updated");
        }
        ServerToAgent::StartHotkeyCapture { target } => {
            tracing::info!(%target, "agent entered 6s hotkey capture mode");
            input_monitor.start_hotkey_capture(target);
        }
        ServerToAgent::BindWaylandShortcut => {
            tracing::info!("agent requesting Wayland GlobalShortcuts portal bind");
            input_monitor.bind_portal_shortcut();
        }
        ServerToAgent::SetPrivilegedInputEnabled { enabled } => {
            tracing::info!(enabled, "agent toggling Polkit privileged input helper");
            input_monitor.set_privileged_helper_enabled(enabled);
            let metrics = {
                let mut guard = shared.lock().unwrap();
                guard.metrics.input = input_monitor.snapshot();
                guard.metrics.clone()
            };
            let _ = out_tx.send(AgentToServer::VisionStatus { metrics }).await;
        }
        ServerToAgent::SetAudioInputDevice { device_id } => {
            tracing::info!(?device_id, "agent switching microphone input device");
            voice_recorder.set_input_device(device_id);
            let devices = list_audio_input_devices();
            let _ = out_tx
                .send(AgentToServer::AudioInputDevices {
                    devices,
                    selected_device: voice_recorder.selected_device(),
                })
                .await;
        }
        ServerToAgent::RefreshAudioInputDevices => {
            let devices = list_audio_input_devices();
            let _ = out_tx
                .send(AgentToServer::AudioInputDevices {
                    devices,
                    selected_device: voice_recorder.selected_device(),
                })
                .await;
        }
    }
}

async fn run_vision_loop(
    vision_cfg: VisionConfig,
    shared: Arc<Mutex<VisionSharedState>>,
    input_monitor: Arc<dyn InputMonitor>,
    mut ctrl_rx: mpsc::UnboundedReceiver<VisionControl>,
    out_tx: mpsc::Sender<AgentToServer>,
) {
    let mut active_source: Option<Box<dyn crate::vision::FrameSource>> = None;
    let mut prev_tiny: Option<Vec<u8>> = None;
    let mut prev_dhash: Option<u64> = None;
    let mut last_encode_at = Instant::now() - Duration::from_secs(10);
    let mut last_status_push = Instant::now() - Duration::from_secs(10);
    let mut last_preview_push = Instant::now() - Duration::from_secs(10);

    loop {
        // 先处理所有挂起的启停控制命令
        while let Ok(ctrl) = ctrl_rx.try_recv() {
            match ctrl {
                VisionControl::SetEnabled(true) => {
                    if active_source.is_none() {
                        match open_frame_source(&vision_cfg).await {
                            Ok(source) => {
                                let backend = source.backend_name().to_string();
                                active_source = Some(source);
                                prev_tiny = None;
                                prev_dhash = None;
                                let metrics = {
                                    let mut guard = shared.lock().unwrap();
                                    guard.capture_enabled = true;
                                    guard.metrics.capturing = true;
                                    guard.metrics.backend = backend;
                                    guard.metrics.last_error = None;
                                    guard.metrics.input = input_monitor.snapshot();
                                    guard.metrics.clone()
                                };
                                let _ = out_tx.send(AgentToServer::VisionStatus { metrics }).await;
                            }
                            Err(err) => {
                                tracing::error!(error = %err, "failed to open frame source");
                                let metrics = {
                                    let mut guard = shared.lock().unwrap();
                                    guard.capture_enabled = false;
                                    guard.metrics.capturing = false;
                                    guard.metrics.last_error = Some(err.to_string());
                                    guard.metrics.input = input_monitor.snapshot();
                                    guard.metrics.clone()
                                };
                                let _ = out_tx.send(AgentToServer::VisionStatus { metrics }).await;
                            }
                        }
                    }
                }
                VisionControl::SetEnabled(false) => {
                    active_source = None;
                    prev_tiny = None;
                    prev_dhash = None;
                    let metrics = {
                        let mut guard = shared.lock().unwrap();
                        guard.capture_enabled = false;
                        guard.metrics.capturing = false;
                        guard.metrics.preview_b64 = None;
                        guard.metrics.input = input_monitor.snapshot();
                        guard.metrics.clone()
                    };
                    let _ = out_tx.send(AgentToServer::VisionStatus { metrics }).await;
                }
            }
        }

        if let Some(source) = active_source.as_mut() {
            match source.next_frame().await {
                Ok(Some(frame)) => {
                    let now = Instant::now();
                    let input_snap = input_monitor.snapshot();
                    let tiny = downsample_to_tiny_rgb(&frame.rgb24, frame.width, frame.height);
                    let signals = analyze_tiny_frame(&tiny, prev_tiny.as_deref(), prev_dhash);
                    prev_tiny = Some(tiny);
                    prev_dhash = Some(signals.dhash);

                    let (encode_keyframe, trigger, pace_state, stag_secs) = {
                        let mut guard = shared.lock().unwrap();
                        let (enc, trig) = guard.fsm.tick(now, &signals, &input_snap);
                        let pace = guard.fsm.pace_state;
                        let stag = guard.fsm.stagnation_secs(now);
                        (enc, trig, pace, stag)
                    };

                    // 动态编码：激战/突变 2 FPS 编码入缓冲，平静期每 1 秒编 1 张 720p JPEG 省 CPU
                    let should_encode = encode_keyframe
                        || now.duration_since(last_encode_at) >= Duration::from_millis(950);
                    if should_encode {
                        if let Ok((b64, ew, eh)) =
                            encode_rgb_region_jpeg_b64(&frame, &CropRegion::Full, 960, 70)
                        {
                            last_encode_at = now;
                            let mut guard = shared.lock().unwrap();
                            guard.ring.push_encoded(BufferedJpegFrame {
                                width: ew,
                                height: eh,
                                jpeg_b64: b64,
                                motion_score: signals.motion_score,
                                captured_at: frame.captured_at,
                            });
                        }
                    }

                    // 每 2 秒生成一张极小 240px 预览图用于 UI 调试卡片（~6KB）
                    let preview_b64 = if now.duration_since(last_preview_push) >= Duration::from_secs(2) {
                        last_preview_push = now;
                        encode_rgb_region_jpeg_b64(&frame, &CropRegion::Full, 240, 58)
                            .ok()
                            .map(|(b64, _, _)| b64)
                    } else {
                        None
                    };

                    let width = frame.width;
                    let height = frame.height;
                    let input_summary_for_trigger = input_snap.window_summary.clone();
                    let trigger_frames = {
                        let mut guard = shared.lock().unwrap();
                        guard.ring.update_latest_raw(frame);
                        guard.metrics.capturing = true;
                        guard.metrics.width = width;
                        guard.metrics.height = height;
                        guard.metrics.motion_score = (signals.motion_score * 1000.0).round() / 1000.0;
                        guard.metrics.mean_luma = (signals.mean_luma * 1000.0).round() / 1000.0;
                        guard.metrics.red_tint_ratio =
                            (signals.red_tint_ratio * 1000.0).round() / 1000.0;
                        guard.metrics.stagnation_secs = stag_secs;
                        guard.metrics.local_pace_state = pace_state;
                        guard.metrics.input = input_snap;
                        if let Some(preview) = preview_b64 {
                            guard.metrics.preview_b64 = Some(preview);
                        }
                        trigger.as_ref().map(|t| guard.ring.sample_for_trigger(t.desired_frames))
                    };

                    if let (Some(decision), Some(frames_b64)) = (trigger, trigger_frames) {
                        if !frames_b64.is_empty() {
                            tracing::info!(
                                reason = %decision.reason,
                                frames = frames_b64.len(),
                                "fusion FSM triggered proactive observation"
                            );
                            let _ = out_tx
                                .send(AgentToServer::TriggerFrameBatch {
                                    reason: decision.reason,
                                    context_hint: decision.context_hint,
                                    input_summary: input_summary_for_trigger,
                                    frames_b64,
                                    captured_at: Utc::now(),
                                })
                                .await;
                        }
                    }

                    if now.duration_since(last_status_push) >= Duration::from_secs(1) {
                        last_status_push = now;
                        let metrics = shared.lock().unwrap().metrics.clone();
                        let _ = out_tx.send(AgentToServer::VisionStatus { metrics }).await;
                    }
                }
                Ok(None) => {
                    // 短暂无新帧（如静止屏幕未刷新），继续等待
                }
                Err(err) => {
                    tracing::error!(error = %err, "frame source errored; stopping capture");
                    active_source = None;
                    let metrics = {
                        let mut guard = shared.lock().unwrap();
                        guard.capture_enabled = false;
                        guard.metrics.capturing = false;
                        guard.metrics.last_error = Some(err.to_string());
                        guard.metrics.clone()
                    };
                    let _ = out_tx.send(AgentToServer::VisionStatus { metrics }).await;
                }
            }
        } else {
            // 未开启抓屏时等待控制指令，同时每 2 秒刷新一次输入遥测
            tokio::select! {
                Some(ctrl) = ctrl_rx.recv() => {
                    let _ = ctrl_rx_reinject_not_needed_handle(ctrl, &vision_cfg, &shared, &input_monitor, &out_tx, &mut active_source).await;
                }
                _ = sleep(Duration::from_secs(2)) => {
                    let metrics = {
                        let mut guard = shared.lock().unwrap();
                        guard.metrics.input = input_monitor.snapshot();
                        guard.metrics.clone()
                    };
                    let _ = out_tx.send(AgentToServer::VisionStatus { metrics }).await;
                }
            }
        }
    }
}

async fn ctrl_rx_reinject_not_needed_handle(
    ctrl: VisionControl,
    vision_cfg: &VisionConfig,
    shared: &Arc<Mutex<VisionSharedState>>,
    input_monitor: &Arc<dyn InputMonitor>,
    out_tx: &mpsc::Sender<AgentToServer>,
    active_source: &mut Option<Box<dyn crate::vision::FrameSource>>,
) {
    match ctrl {
        VisionControl::SetEnabled(true) => {
            if active_source.is_none() {
                match open_frame_source(vision_cfg).await {
                    Ok(source) => {
                        let backend = source.backend_name().to_string();
                        *active_source = Some(source);
                        let metrics = {
                            let mut guard = shared.lock().unwrap();
                            guard.capture_enabled = true;
                            guard.metrics.capturing = true;
                            guard.metrics.backend = backend;
                            guard.metrics.last_error = None;
                            guard.metrics.input = input_monitor.snapshot();
                            guard.metrics.clone()
                        };
                        let _ = out_tx.send(AgentToServer::VisionStatus { metrics }).await;
                    }
                    Err(err) => {
                        tracing::error!(error = %err, "failed to open frame source");
                        let metrics = {
                            let mut guard = shared.lock().unwrap();
                            guard.capture_enabled = false;
                            guard.metrics.capturing = false;
                            guard.metrics.last_error = Some(err.to_string());
                            guard.metrics.input = input_monitor.snapshot();
                            guard.metrics.clone()
                        };
                        let _ = out_tx.send(AgentToServer::VisionStatus { metrics }).await;
                    }
                }
            }
        }
        VisionControl::SetEnabled(false) => {
            *active_source = None;
            let metrics = {
                let mut guard = shared.lock().unwrap();
                guard.capture_enabled = false;
                guard.metrics.capturing = false;
                guard.metrics.preview_b64 = None;
                guard.metrics.input = input_monitor.snapshot();
                guard.metrics.clone()
            };
            let _ = out_tx.send(AgentToServer::VisionStatus { metrics }).await;
        }
    }
}
