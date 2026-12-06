pub mod folder_replay;

#[cfg(all(target_os = "linux", feature = "pipewire-capture"))]
pub mod linux_pipewire;

#[cfg(target_os = "windows")]
pub mod windows_stub;

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use companion_protocol::VisionConfig;

/// 跨平台统一原始帧（Linux PipeWire / 未来 Windows WGC / 离线回放均输出此结构）
#[derive(Debug, Clone)]
pub struct RawRgbFrame {
    pub width: u32,
    pub height: u32,
    pub rgb24: Vec<u8>,
    pub captured_at: DateTime<Utc>,
}

/// 跨平台唯一与操作系统抓屏绑定的抽象接口
#[async_trait]
pub trait FrameSource: Send {
    fn backend_name(&self) -> &'static str;
    async fn next_frame(&mut self) -> Result<Option<RawRgbFrame>>;
}

/// 统一工厂：按配置与目标平台选择抓屏后端
pub async fn open_frame_source(cfg: &VisionConfig) -> Result<Box<dyn FrameSource>> {
    let backend = cfg.capture_backend.trim().to_ascii_lowercase();
    let fps = cfg.signal_fps.clamp(1, 5);

    match backend.as_str() {
        "disabled" => bail!("vision capture backend is disabled in config"),
        "folder_replay" => {
            let dir = cfg
                .replay_dir
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow::anyhow!("replay_dir must be set for folder_replay backend"))?;
            Ok(Box::new(folder_replay::FolderReplaySource::open(dir, fps)?))
        }
        "portal_pipewire" => open_linux_portal(fps).await,
        "gamescope_pipewire" => open_linux_gamescope(fps).await,
        "auto" | "" => {
            #[cfg(all(target_os = "linux", feature = "pipewire-capture"))]
            {
                if is_gamescope_session() {
                    tracing::info!("detected Gamescope session, using gamescope_pipewire backend");
                    return open_linux_gamescope(fps).await;
                }
                open_linux_portal(fps).await
            }
            #[cfg(target_os = "windows")]
            {
                Ok(Box::new(windows_stub::WindowsCaptureStub::new()))
            }
            #[cfg(not(any(all(target_os = "linux", feature = "pipewire-capture"), target_os = "windows")))]
            {
                bail!("no native capture backend enabled for this target")
            }
        }
        other => bail!("unsupported capture_backend '{other}'"),
    }
}

#[cfg(all(target_os = "linux", feature = "pipewire-capture"))]
fn is_gamescope_session() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP")
        .map(|v| v.to_ascii_lowercase().contains("gamescope"))
        .unwrap_or(false)
        || std::env::var("GAMESCOPE_WAYLAND_DISPLAY").is_ok()
}

#[cfg(all(target_os = "linux", feature = "pipewire-capture"))]
async fn open_linux_portal(fps: u32) -> Result<Box<dyn FrameSource>> {
    Ok(Box::new(linux_pipewire::PortalPipeWireSource::open(fps).await?))
}

#[cfg(not(all(target_os = "linux", feature = "pipewire-capture")))]
async fn open_linux_portal(_fps: u32) -> Result<Box<dyn FrameSource>> {
    bail!("portal_pipewire backend is only available on Linux with feature 'pipewire-capture'")
}

#[cfg(all(target_os = "linux", feature = "pipewire-capture"))]
async fn open_linux_gamescope(fps: u32) -> Result<Box<dyn FrameSource>> {
    Ok(Box::new(linux_pipewire::GamescopePipeWireSource::open(fps)?))
}

#[cfg(not(all(target_os = "linux", feature = "pipewire-capture")))]
async fn open_linux_gamescope(_fps: u32) -> Result<Box<dyn FrameSource>> {
    bail!("gamescope_pipewire backend is only available on Linux with feature 'pipewire-capture'")
}
