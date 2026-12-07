use std::collections::VecDeque;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use companion_protocol::AudioInputDevice;
use cpal::SampleFormat;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use tokio::sync::mpsc;

use crate::audio::pcm::{LinearResampler, encode_wav_pcm16, f32_to_pcm16, mix_to_mono};
use crate::audio::player::AudioPlayer;
use crate::audio::vad::{AdaptiveEnergyVad, VadConfig, VadEvent, compute_rms};

#[derive(Debug, Clone)]
pub struct CapturedSpeech {
    pub sample_rate: u32,
    pub pcm16: Vec<i16>,
    /// "ptt" | "vad"
    pub source: String,
}

#[derive(Debug, Clone)]
pub enum MicEvent {
    /// VAD 检测到玩家开口插话（立刻触发打断）
    VadSpeechStart,
    /// 一段完整人声录音完成（来自自定义 PTT 松开 或 VAD 收尾）
    SpeechCaptured(CapturedSpeech),
}

struct RecorderState {
    ptt_active: bool,
    vad_enabled: bool,
    pre_roll: VecDeque<f32>,
    ptt_buffer: Vec<f32>,
    vad: AdaptiveEnergyVad,
}

struct ActiveCapture {
    stop_flag: Arc<AtomicBool>,
    #[cfg(target_os = "linux")]
    child_pid: Option<u32>,
}

impl ActiveCapture {
    fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        #[cfg(target_os = "linux")]
        if let Some(pid) = self.child_pid {
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGTERM);
            }
        }
    }
}

/// 枚举本机可用的麦克风输入设备：
/// - Linux PipeWire 环境优先通过 `pactl` 返回真实输入源（自动过滤 `.monitor` 回环设备），可直连物理麦绕过 EasyEffects；
/// - Windows / macOS 或无 PipeWire 环境自动回退 `cpal` 原生输入设备枚举。
pub fn list_audio_input_devices() -> Vec<AudioInputDevice> {
    #[cfg(target_os = "linux")]
    {
        let pw = list_pipewire_input_devices();
        if !pw.is_empty() {
            return pw;
        }
    }
    list_cpal_input_devices()
}

fn list_cpal_input_devices() -> Vec<AudioInputDevice> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|d| d.name().ok());
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for dev in devices {
        if let Ok(name) = dev.name() {
            if name.trim().is_empty() {
                continue;
            }
            let is_default = default_name.as_deref() == Some(name.as_str());
            out.push(AudioInputDevice {
                id: name.clone(),
                label: name,
                is_default,
            });
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn list_pipewire_input_devices() -> Vec<AudioInputDevice> {
    use std::process::Command;

    let default_source = Command::new("pactl")
        .env("LANG", "C")
        .arg("get-default-source")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    let Ok(output) = Command::new("pactl")
        .env("LANG", "C")
        .args(["list", "sources"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let mut devices = Vec::new();
    let mut cur_name: Option<String> = None;
    let mut cur_desc: Option<String> = None;

    let flush = |name: &mut Option<String>,
                 desc: &mut Option<String>,
                 devices: &mut Vec<AudioInputDevice>| {
        if let Some(n) = name.take() {
            let d = desc.take().unwrap_or_else(|| n.clone());
            // 过滤输出设备的 .monitor 回环源，只展示真实麦克风和虚拟麦克风
            if !n.ends_with(".monitor") {
                let is_default = !default_source.is_empty() && n == default_source;
                devices.push(AudioInputDevice {
                    id: n,
                    label: d,
                    is_default,
                });
            }
        } else {
            *desc = None;
        }
    };

    for raw_line in text.lines() {
        let line = raw_line.trim_end();
        if line.starts_with("Source #") {
            flush(&mut cur_name, &mut cur_desc, &mut devices);
            continue;
        }
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("Name:") {
            cur_name = Some(rest.trim().to_string());
        } else if let Some(rest) = trimmed.strip_prefix("Description:") {
            cur_desc = Some(rest.trim().to_string());
        }
    }
    flush(&mut cur_name, &mut cur_desc, &mut devices);

    // 物理硬件麦克风排在前面，虚拟混音源（如 easyeffects_source）靠后，方便用户优先选硬件麦
    devices.sort_by_key(|d| {
        let is_virtual = d.id.contains("easyeffects") || d.id.contains("virtual");
        (is_virtual, !d.is_default, d.label.clone())
    });
    devices
}

#[cfg(target_os = "linux")]
fn link_pipewire_source_directly(
    target_source: &str,
    dest_node: &str,
    stop_flag: &Arc<AtomicBool>,
) {
    use std::process::Command;

    let dest_port = format!("{dest_node}:input_MONO");
    let src_prefix = format!("{target_source}:");

    for _attempt in 0..25 {
        if stop_flag.load(Ordering::Relaxed) {
            return;
        }
        let inputs_out = Command::new("pw-link").arg("-i").output();
        let dest_ready = inputs_out
            .ok()
            .filter(|o| o.status.success())
            .is_some_and(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .any(|l| l.trim() == dest_port)
            });

        if !dest_ready {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }

        let Ok(outputs_out) = Command::new("pw-link").arg("-o").output() else {
            return;
        };
        if !outputs_out.status.success() {
            return;
        }

        let src_ports: Vec<String> = String::from_utf8_lossy(&outputs_out.stdout)
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with(&src_prefix))
            .map(ToOwned::to_owned)
            .collect();

        let mut linked = 0usize;
        for sp in &src_ports {
            if let Ok(st) = Command::new("pw-link").args([sp.as_str(), dest_port.as_str()]).status() {
                if st.success() {
                    linked += 1;
                }
            }
        }
        tracing::info!(
            target = %target_source,
            dest = %dest_port,
            linked_ports = linked,
            "linked PipeWire microphone directly (bypassing EasyEffects)"
        );
        return;
    }

    tracing::warn!(
        target = %target_source,
        dest = %dest_port,
        "timed out waiting for PipeWire input port to link directly"
    );
}

/// 跨平台麦克风采集器（Linux PipeWire `pw-record` 直连指定源 + 跨平台 `cpal` 回退）：
/// - 支持运行中热切换麦克风输入设备，无需重启；
/// - 同时支持自定义键盘/手柄 PTT 录制（含 250ms pre-roll）与可选常开麦 VAD 自动切片；
/// - AI 播放 TTS 期间自动提高 VAD 门限，降低外放残余回声误打断概率。
pub struct VoiceRecorder {
    state: Arc<Mutex<RecorderState>>,
    player: Arc<dyn AudioPlayer>,
    event_tx: mpsc::UnboundedSender<MicEvent>,
    available: Arc<AtomicBool>,
    selected_device: Arc<Mutex<Option<String>>>,
    active_capture: Arc<Mutex<Option<ActiveCapture>>>,
}

impl Drop for VoiceRecorder {
    fn drop(&mut self) {
        if let Some(cap) = self.active_capture.lock().unwrap().take() {
            cap.stop();
        }
    }
}

impl VoiceRecorder {
    pub fn start(
        vad_enabled: bool,
        player: Arc<dyn AudioPlayer>,
        event_tx: mpsc::UnboundedSender<MicEvent>,
    ) -> Self {
        let state = Arc::new(Mutex::new(RecorderState {
            ptt_active: false,
            vad_enabled,
            pre_roll: VecDeque::with_capacity(4800),
            ptt_buffer: Vec::new(),
            vad: AdaptiveEnergyVad::new(VadConfig::default()),
        }));
        let available = Arc::new(AtomicBool::new(false));
        let selected_device = Arc::new(Mutex::new(None));
        let active_capture = Arc::new(Mutex::new(None));

        let recorder = Self {
            state,
            player,
            event_tx,
            available,
            selected_device,
            active_capture,
        };
        recorder.restart_capture(None);
        recorder
    }

    pub fn is_available(&self) -> bool {
        self.available.load(Ordering::SeqCst)
    }

    pub fn selected_device(&self) -> Option<String> {
        self.selected_device.lock().unwrap().clone()
    }

    /// 热切换麦克风输入设备（None = 系统默认），立刻生效无需重启
    pub fn set_input_device(&self, device_id: Option<String>) {
        let normalized = device_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        {
            let mut cur = self.selected_device.lock().unwrap();
            if *cur == normalized && self.active_capture.lock().unwrap().is_some() {
                return;
            }
            *cur = normalized.clone();
        }
        {
            let mut st = self.state.lock().unwrap();
            st.pre_roll.clear();
            st.ptt_buffer.clear();
            st.vad.reset_state();
        }
        self.restart_capture(normalized);
    }

    fn restart_capture(&self, device_id: Option<String>) {
        if let Some(prev) = self.active_capture.lock().unwrap().take() {
            prev.stop();
        }
        self.available.store(false, Ordering::SeqCst);

        #[cfg(target_os = "linux")]
        {
            if let Some(handle) = self.try_spawn_pw_record(device_id.clone()) {
                *self.active_capture.lock().unwrap() = Some(handle);
                return;
            }
        }

        let handle = self.spawn_cpal_capture(device_id);
        *self.active_capture.lock().unwrap() = Some(handle);
    }

    #[cfg(target_os = "linux")]
    fn try_spawn_pw_record(&self, device_id: Option<String>) -> Option<ActiveCapture> {
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        static NODE_SEQ: AtomicU64 = AtomicU64::new(1);
        let seq = NODE_SEQ.fetch_add(1, Ordering::Relaxed);
        let node_name = format!("game_companion_mic_{}_{}", std::process::id(), seq);

        let mut cmd = Command::new("pw-record");
        if device_id.is_some() {
            // 关键：使用 --target 0 禁用自动连接，避免 EasyEffects 全局劫持重连到 easyeffects_source，
            // 随后由下方 pw-link 直接把用户指定的源端口硬连到本节点。
            cmd.args(["--target", "0"]);
        }
        cmd.args([
            "--channel-map",
            "MONO",
            "--rate",
            "16000",
            "--channels",
            "1",
            "--format",
            "s16",
            "--latency",
            "30ms",
            "-P",
            &format!("node.name={node_name}"),
            "--raw",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

        // 确保主程序异常退出时由内核自动终止 pw-record 子进程
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                tracing::debug!(error = %err, "pw-record unavailable, falling back to cpal");
                return None;
            }
        };

        let pid = child.id();
        let Some(mut stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        };

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop_flag);
        let state_thread = Arc::clone(&self.state);
        let player_thread = Arc::clone(&self.player);
        let tx_thread = self.event_tx.clone();
        let available_thread = Arc::clone(&self.available);
        let explicit_target = device_id.clone();
        let target_label = device_id.unwrap_or_else(|| "default".to_string());

        if let Some(target_source) = explicit_target {
            let node_for_link = node_name.clone();
            let stop_for_link = Arc::clone(&stop_flag);
            std::thread::Builder::new()
                .name("audio-pw-link".to_string())
                .spawn(move || {
                    link_pipewire_source_directly(&target_source, &node_for_link, &stop_for_link);
                })
                .ok();
        }

        tracing::info!(
            target = %target_label,
            node = %node_name,
            pid,
            "opened PipeWire pw-record 16kHz mono microphone stream"
        );
        available_thread.store(true, Ordering::SeqCst);

        std::thread::Builder::new()
            .name("audio-input-pw".to_string())
            .spawn(move || {
                // 30ms @ 16kHz s16le mono = 480 samples = 960 bytes
                let mut buf = [0u8; 960];
                let mut carry: Option<u8> = None;

                while !stop_thread.load(Ordering::Relaxed) {
                    match stdout.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let mut samples = Vec::with_capacity((n + 1) / 2);
                            let mut start = 0;
                            if let Some(prev_byte) = carry.take() {
                                let sample = i16::from_le_bytes([prev_byte, buf[0]]);
                                samples.push(sample as f32 / i16::MAX as f32);
                                start = 1;
                            }
                            let slice = &buf[start..n];
                            let mut chunks = slice.chunks_exact(2);
                            for pair in &mut chunks {
                                let sample = i16::from_le_bytes([pair[0], pair[1]]);
                                samples.push(sample as f32 / i16::MAX as f32);
                            }
                            if let Some(&rem) = chunks.remainder().first() {
                                carry = Some(rem);
                            }
                            feed_samples_16k(&state_thread, &player_thread, &tx_thread, &samples);
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(err) => {
                            if !stop_thread.load(Ordering::Relaxed) {
                                tracing::warn!(error = %err, "pw-record stdout read error");
                            }
                            break;
                        }
                    }
                }

                let _ = child.kill();
                let _ = child.wait();
                tracing::info!(target = %target_label, "stopped PipeWire pw-record stream");
            })
            .ok();

        Some(ActiveCapture {
            stop_flag,
            child_pid: Some(pid),
        })
    }

    fn spawn_cpal_capture(&self, device_id: Option<String>) -> ActiveCapture {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop_flag);
        let state_thread = Arc::clone(&self.state);
        let player_thread = Arc::clone(&self.player);
        let tx_thread = self.event_tx.clone();
        let available_thread = Arc::clone(&self.available);

        std::thread::Builder::new()
            .name("audio-input-cpal".to_string())
            .spawn(move || {
                let host = cpal::default_host();
                let device = device_id
                    .as_deref()
                    .and_then(|wanted| {
                        host.input_devices()
                            .ok()?
                            .find(|d| d.name().ok().as_deref() == Some(wanted))
                    })
                    .or_else(|| host.default_input_device());

                let Some(device) = device else {
                    tracing::warn!("no microphone input device found; voice input disabled");
                    return;
                };
                let Ok(config) = device.default_input_config() else {
                    tracing::warn!("failed to query microphone input config");
                    return;
                };

                let device_name = device
                    .name()
                    .unwrap_or_else(|_| "unknown-input".to_string());
                let src_rate = config.sample_rate().0;
                let channels = config.channels() as usize;
                let sample_format = config.sample_format();
                let stream_cfg: cpal::StreamConfig = config.into();
                tracing::info!(
                    %device_name,
                    src_rate,
                    channels,
                    ?sample_format,
                    "opened cpal microphone input stream"
                );

                let resampler = Arc::new(Mutex::new(LinearResampler::new(src_rate, 16_000)));
                let state_cb = Arc::clone(&state_thread);
                let tx_cb = tx_thread.clone();
                let player_cb = Arc::clone(&player_thread);

                let handle_mono_f32 = move |mono: Vec<f32>| {
                    let samples_16k = resampler.lock().unwrap().push(&mono);
                    feed_samples_16k(&state_cb, &player_cb, &tx_cb, &samples_16k);
                };

                let err_fn = |err| tracing::warn!(error = %err, "microphone stream error");
                let stream_res = match sample_format {
                    SampleFormat::F32 => {
                        let cb = handle_mono_f32;
                        device.build_input_stream(
                            &stream_cfg,
                            move |data: &[f32], _| cb(mix_to_mono(data, channels)),
                            err_fn,
                            None,
                        )
                    }
                    SampleFormat::I16 => {
                        let cb = handle_mono_f32;
                        device.build_input_stream(
                            &stream_cfg,
                            move |data: &[i16], _| {
                                let f: Vec<f32> = data
                                    .iter()
                                    .map(|&s| s as f32 / i16::MAX as f32)
                                    .collect();
                                cb(mix_to_mono(&f, channels));
                            },
                            err_fn,
                            None,
                        )
                    }
                    SampleFormat::U16 => {
                        let cb = handle_mono_f32;
                        device.build_input_stream(
                            &stream_cfg,
                            move |data: &[u16], _| {
                                let f: Vec<f32> = data
                                    .iter()
                                    .map(|&s| (s as f32 - 32768.0) / 32768.0)
                                    .collect();
                                cb(mix_to_mono(&f, channels));
                            },
                            err_fn,
                            None,
                        )
                    }
                    other => {
                        tracing::warn!(?other, "unsupported microphone sample format");
                        return;
                    }
                };

                match stream_res {
                    Ok(stream) => {
                        if let Err(err) = stream.play() {
                            tracing::warn!(error = %err, "failed to start microphone stream");
                            return;
                        }
                        available_thread.store(true, Ordering::SeqCst);
                        while !stop_thread.load(Ordering::Relaxed) {
                            std::thread::sleep(Duration::from_millis(100));
                        }
                        drop(stream);
                        tracing::info!(%device_name, "stopped cpal microphone stream");
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "failed to build microphone stream");
                    }
                }
            })
            .ok();

        ActiveCapture {
            stop_flag,
            #[cfg(target_os = "linux")]
            child_pid: None,
        }
    }

    pub fn set_vad_enabled(&self, enabled: bool) {
        let mut st = self.state.lock().unwrap();
        st.vad_enabled = enabled;
        if !enabled {
            st.vad.reset_state();
        }
    }

    /// 响应自定义键盘/手柄 PTT 状态切换：按下开始收音，松开立刻吐出完整 16kHz PCM16 片段
    pub fn set_ptt_active(&self, active: bool) {
        let finished = {
            let mut guard = self.state.lock().unwrap();
            let st = &mut *guard;
            if active && !st.ptt_active {
                st.ptt_active = true;
                st.vad.reset_state();
                st.ptt_buffer.clear();
                st.ptt_buffer.extend(st.pre_roll.iter().copied());
                None
            } else if !active && st.ptt_active {
                st.ptt_active = false;
                let samples = std::mem::take(&mut st.ptt_buffer);
                finalize_speech_clip(samples, "ptt")
            } else {
                None
            }
        };

        if let Some(clip) = finished {
            let _ = self.event_tx.send(MicEvent::SpeechCaptured(clip));
        }
    }
}

fn feed_samples_16k(
    state: &Arc<Mutex<RecorderState>>,
    player: &Arc<dyn AudioPlayer>,
    event_tx: &mpsc::UnboundedSender<MicEvent>,
    samples_16k: &[f32],
) {
    if samples_16k.is_empty() {
        return;
    }

    let mut st = state.lock().unwrap();
    if st.ptt_active {
        // 最多保留 25 秒单次 PTT 录音
        if st.ptt_buffer.len() < 16_000 * 25 {
            st.ptt_buffer.extend_from_slice(samples_16k);
        }
        return;
    }

    // 维护 250ms pre-roll，让按下 PTT 瞬间不丢开头半个字
    for &s in samples_16k {
        if st.pre_roll.len() >= 4000 {
            st.pre_roll.pop_front();
        }
        st.pre_roll.push_back(s);
    }

    if st.vad_enabled {
        // AI 播放语音期间适当抬高 VAD 阈值防轻回声误打断
        let boost = if player.is_playing() { 0.85 } else { 0.0 };
        for ev in st.vad.process_16k(samples_16k, boost) {
            match ev {
                VadEvent::SpeechStart => {
                    let _ = event_tx.send(MicEvent::VadSpeechStart);
                }
                VadEvent::SpeechEnd(seg) => {
                    if let Some(clip) = finalize_speech_clip(seg, "vad") {
                        let _ = event_tx.send(MicEvent::SpeechCaptured(clip));
                    }
                }
            }
        }
    }
}

/// 过滤极短/纯静音片段，对偏小音量做温和增益并保存最近一次调试录音至 /tmp/game-companion-last-mic.wav
fn finalize_speech_clip(mut samples: Vec<f32>, source: &str) -> Option<CapturedSpeech> {
    let min_samples = if source == "ptt" { 4000 } else { 3200 };
    let duration_secs = samples.len() as f32 / 16_000.0;
    if samples.len() < min_samples {
        tracing::debug!(source, duration_secs, "dropped too-short mic clip");
        return None;
    }

    let rms = compute_rms(&samples);
    let peak = samples
        .iter()
        .fold(0.0f32, |acc, &s| acc.max(s.abs()));

    tracing::info!(
        source,
        duration_secs = format!("{duration_secs:.2}"),
        rms = format!("{rms:.4}"),
        peak = format!("{peak:.4}"),
        "finalized microphone speech clip"
    );

    // 过滤纯静音/硬件静音状态，避免 SenseVoice 对死静产生 "The." / "!" 幻觉
    if peak < 0.004 || rms < 0.0008 {
        tracing::warn!(
            source,
            duration_secs = format!("{duration_secs:.2}"),
            rms = format!("{rms:.4}"),
            peak = format!("{peak:.4}"),
            "microphone clip is near-silent (check mute switch or EasyEffects gate)"
        );
        return None;
    }

    // 温和自动增益：偏小人声提升至合适识别电平（最高 4x，峰值上限 0.85 防削波）
    if peak > 0.004 && peak < 0.25 {
        let gain = (0.45 / peak).min(4.0);
        for s in &mut samples {
            *s = (*s * gain).clamp(-0.92, 0.92);
        }
    }

    let pcm16 = f32_to_pcm16(&samples);
    let wav = encode_wav_pcm16(16_000, &pcm16);
    let _ = std::fs::write("/tmp/game-companion-last-mic.wav", wav);

    Some(CapturedSpeech {
        sample_rate: 16_000,
        pcm16,
        source: source.to_string(),
    })
}
