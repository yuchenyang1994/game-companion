use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use async_trait::async_trait;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::audio::pcm::{pcm16_to_f32, resample_mono_f32};

/// 跨平台本地音频播放抽象（支持基于 turn_id 的 <10ms 瞬时清队列打断）
#[async_trait]
pub trait AudioPlayer: Send + Sync {
    async fn enqueue_pcm16(&self, turn_id: u64, sample_rate: u32, samples: &[i16]) -> Result<()>;
    async fn cancel_turn(&self, turn_id: u64) -> Result<()>;
    fn current_turn_id(&self) -> u64;
    fn is_playing(&self) -> bool;
}

/// 尝试打开本机默认音频输出设备（Linux PipeWire/ALSA 与 Windows WASAPI 通用），无声卡时优雅降级为 Stub
pub fn open_audio_player() -> Arc<dyn AudioPlayer> {
    match CpalAudioPlayer::start() {
        Ok(player) => {
            tracing::info!(
                sample_rate = player.device_sample_rate,
                channels = player.device_channels,
                "opened cpal audio output device"
            );
            Arc::new(player)
        }
        Err(err) => {
            tracing::warn!(error = %err, "no audio output device available; falling back to StubAudioPlayer");
            Arc::new(StubAudioPlayer::default())
        }
    }
}

struct PlaybackShared {
    queue: Mutex<VecDeque<f32>>,
    min_valid_turn: AtomicU64,
    last_turn: AtomicU64,
    playing: AtomicBool,
}

/// 基于 cpal 的跨平台低延迟可打断播放器（单声道流实时重采样到声卡采样率，cancel_turn 瞬间清空缓冲）
pub struct CpalAudioPlayer {
    shared: Arc<PlaybackShared>,
    device_sample_rate: u32,
    device_channels: u16,
}

impl CpalAudioPlayer {
    pub fn start() -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .context("no default output audio device")?;
        let supported = device
            .default_output_config()
            .context("failed to query default output audio config")?;
        let device_sample_rate = supported.sample_rate().0;
        let device_channels = supported.channels();

        let shared = Arc::new(PlaybackShared {
            queue: Mutex::new(VecDeque::with_capacity(device_sample_rate as usize * 10)),
            min_valid_turn: AtomicU64::new(0),
            last_turn: AtomicU64::new(0),
            playing: AtomicBool::new(false),
        });

        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<()>>(1);
        let shared_thread = Arc::clone(&shared);

        // cpal::Stream 在部分平台 !Send，放在独立音频守护线程保活
        std::thread::Builder::new()
            .name("audio-output".to_string())
            .spawn(move || {
                let host = cpal::default_host();
                let Some(device) = host.default_output_device() else {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("output device disappeared")));
                    return;
                };
                let Ok(config) = device.default_output_config() else {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("failed to get output config")));
                    return;
                };
                let channels = config.channels() as usize;
                let stream_cfg: cpal::StreamConfig = config.into();
                let shared_cb = Arc::clone(&shared_thread);

                let stream_res = device.build_output_stream(
                    &stream_cfg,
                    move |data: &mut [f32], _| {
                        let mut q = shared_cb.queue.lock().unwrap();
                        if q.is_empty() {
                            shared_cb.playing.store(false, Ordering::Relaxed);
                            data.fill(0.0);
                            return;
                        }
                        shared_cb.playing.store(true, Ordering::Relaxed);
                        for frame in data.chunks_mut(channels) {
                            let sample = q.pop_front().unwrap_or(0.0);
                            for ch in frame.iter_mut() {
                                *ch = sample;
                            }
                        }
                        if q.is_empty() {
                            shared_cb.playing.store(false, Ordering::Relaxed);
                        }
                    },
                    |err| tracing::warn!(error = %err, "audio output stream error"),
                    None,
                );

                match stream_res {
                    Ok(stream) => {
                        if let Err(err) = stream.play() {
                            let _ = ready_tx.send(Err(anyhow::anyhow!("stream.play failed: {err}")));
                            return;
                        }
                        let _ = ready_tx.send(Ok(()));
                        loop {
                            std::thread::sleep(Duration::from_secs(60));
                        }
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(anyhow::anyhow!("build_output_stream failed: {err}")));
                    }
                }
            })
            .context("failed to spawn audio output thread")?;

        ready_rx
            .recv_timeout(Duration::from_secs(3))
            .context("timed out initializing audio output")??;

        Ok(Self {
            shared,
            device_sample_rate,
            device_channels,
        })
    }
}

#[async_trait]
impl AudioPlayer for CpalAudioPlayer {
    async fn enqueue_pcm16(&self, turn_id: u64, sample_rate: u32, samples: &[i16]) -> Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        // 已过期/被打断的 turn_id 音频块直接丢弃
        let min_valid = self.shared.min_valid_turn.load(Ordering::SeqCst);
        if turn_id < min_valid {
            return Ok(());
        }

        self.shared.last_turn.store(turn_id, Ordering::SeqCst);
        let mono_f32 = pcm16_to_f32(samples);
        let resampled = resample_mono_f32(&mono_f32, sample_rate, self.device_sample_rate);

        let mut q = self.shared.queue.lock().unwrap();
        // 二次检查避免与 cancel_turn 并发竞态
        if turn_id < self.shared.min_valid_turn.load(Ordering::SeqCst) {
            return Ok(());
        }
        q.extend(resampled);
        self.shared.playing.store(true, Ordering::Relaxed);
        Ok(())
    }

    async fn cancel_turn(&self, turn_id: u64) -> Result<()> {
        self.shared
            .min_valid_turn
            .fetch_max(turn_id.saturating_add(1), Ordering::SeqCst);
        let mut q = self.shared.queue.lock().unwrap();
        q.clear();
        self.shared.playing.store(false, Ordering::Relaxed);
        tracing::debug!(turn_id, "cpal playback queue cleared (<10ms barge-in)");
        Ok(())
    }

    fn current_turn_id(&self) -> u64 {
        self.shared.last_turn.load(Ordering::SeqCst)
    }

    fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }
}

/// 无声卡/无头测试环境兜底播放器
pub struct StubAudioPlayer {
    active_turn: AtomicU64,
}

impl Default for StubAudioPlayer {
    fn default() -> Self {
        Self {
            active_turn: AtomicU64::new(0),
        }
    }
}

#[async_trait]
impl AudioPlayer for StubAudioPlayer {
    async fn enqueue_pcm16(&self, turn_id: u64, sample_rate: u32, samples: &[i16]) -> Result<()> {
        self.active_turn.store(turn_id, Ordering::SeqCst);
        tracing::debug!(
            turn_id,
            sample_rate,
            samples = samples.len(),
            "stub audio player received chunk"
        );
        Ok(())
    }

    async fn cancel_turn(&self, turn_id: u64) -> Result<()> {
        self.active_turn.fetch_max(turn_id + 1, Ordering::SeqCst);
        Ok(())
    }

    fn current_turn_id(&self) -> u64 {
        self.active_turn.load(Ordering::SeqCst)
    }

    fn is_playing(&self) -> bool {
        false
    }
}
