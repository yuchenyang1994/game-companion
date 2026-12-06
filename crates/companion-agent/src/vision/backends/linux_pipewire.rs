use std::os::fd::{AsRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::Once;

use anyhow::{Context, Result, bail};
use ashpd::desktop::screencast::{CursorMode, Screencast, SourceType};
use ashpd::desktop::{PersistMode, Session};
use async_trait::async_trait;
use chrono::Utc;
use directories::ProjectDirs;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;

use crate::vision::backends::{FrameSource, RawRgbFrame};

static GST_INIT: Once = Once::new();

fn ensure_gst_init() -> Result<()> {
    let mut init_err = None;
    GST_INIT.call_once(|| {
        if let Err(err) = gst::init() {
            init_err = Some(err);
        }
    });
    if let Some(err) = init_err {
        bail!("failed to initialize GStreamer: {err}");
    }
    Ok(())
}

struct GstPipeWirePipeline {
    pipeline: gst::Pipeline,
    appsink: gst_app::AppSink,
    _owned_fd: Option<OwnedFd>,
}

impl GstPipeWirePipeline {
    fn start(fd: Option<OwnedFd>, node_id: Option<u32>, fps: u32) -> Result<Self> {
        ensure_gst_init()?;

        let desc = format!(
            "pipewiresrc name=src do-timestamp=true keepalive-time=1000 ! \
             videorate ! video/x-raw,framerate={fps}/1 ! \
             queue leaky=downstream max-size-buffers=2 ! \
             videoconvert ! video/x-raw,format=RGB ! \
             appsink name=sink max-buffers=1 drop=true sync=false"
        );
        let elem = gst::parse::launch(&desc)
            .with_context(|| format!("failed to construct GStreamer pipeline: {desc}"))?;
        let pipeline = elem
            .downcast::<gst::Pipeline>()
            .map_err(|_| anyhow::anyhow!("parsed element is not a GstPipeline"))?;

        let src = pipeline
            .by_name("src")
            .context("pipewiresrc element missing")?;
        if let Some(ref owned_fd) = fd {
            src.set_property("fd", owned_fd.as_raw_fd());
        }
        if let Some(id) = node_id {
            src.set_property("path", id.to_string());
        }

        let sink_elem = pipeline.by_name("sink").context("appsink element missing")?;
        let appsink = sink_elem
            .downcast::<gst_app::AppSink>()
            .map_err(|_| anyhow::anyhow!("sink element is not an AppSink"))?;

        pipeline
            .set_state(gst::State::Playing)
            .context("failed to set GStreamer PipeWire pipeline to Playing")?;

        Ok(Self {
            pipeline,
            appsink,
            _owned_fd: fd,
        })
    }

    async fn pull_rgb_frame(&self) -> Result<Option<RawRgbFrame>> {
        let sink = self.appsink.clone();
        let bus = self.pipeline.bus();

        tokio::task::spawn_blocking(move || -> Result<Option<RawRgbFrame>> {
            if let Some(bus) = bus {
                while let Some(msg) = bus.pop() {
                    if let gst::MessageView::Error(err) = msg.view() {
                        bail!(
                            "GStreamer pipeline error from {:?}: {} ({:?})",
                            err.src().map(|s| s.path_string()),
                            err.error(),
                            err.debug()
                        );
                    }
                }
            }

            let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_mseconds(1200)) else {
                return Ok(None);
            };

            let caps = sample.caps().context("GStreamer sample missing caps")?;
            let info = gst_video::VideoInfo::from_caps(caps)
                .context("failed to parse GStreamer VideoInfo")?;
            let width = info.width();
            let height = info.height();
            let stride = info.stride()[0] as usize;
            let row_bytes = (width as usize) * 3;

            let buffer = sample.buffer().context("GStreamer sample missing buffer")?;
            let map = buffer
                .map_readable()
                .context("failed to map GStreamer video buffer readable")?;
            let raw = map.as_slice();

            let mut rgb24 = Vec::with_capacity(row_bytes * height as usize);
            if stride == row_bytes && raw.len() >= row_bytes * height as usize {
                rgb24.extend_from_slice(&raw[..row_bytes * height as usize]);
            } else {
                for y in 0..height as usize {
                    let start = y * stride;
                    let end = start + row_bytes;
                    if end <= raw.len() {
                        rgb24.extend_from_slice(&raw[start..end]);
                    }
                }
            }

            Ok(Some(RawRgbFrame {
                width,
                height,
                rgb24,
                captured_at: Utc::now(),
            }))
        })
        .await
        .context("GStreamer frame pull task panicked")?
    }
}

impl Drop for GstPipeWirePipeline {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// Linux Wayland 桌面抓屏（KDE / GNOME / Hyprland）：
/// 通过 xdg-desktop-portal ScreenCast 授权并持久化 restore_token（后续免弹窗），再由 GStreamer pipewiresrc 拉帧。
pub struct PortalPipeWireSource {
    _session: Session<'static, Screencast<'static>>,
    gst: GstPipeWirePipeline,
}

impl PortalPipeWireSource {
    pub async fn open(fps: u32) -> Result<Self> {
        let saved_token = load_restore_token();
        let proxy = Screencast::new()
            .await
            .context("failed to connect to org.freedesktop.portal.ScreenCast")?;
        let session = proxy
            .create_session()
            .await
            .context("portal create_session failed")?;

        proxy
            .select_sources(
                &session,
                CursorMode::Embedded,
                SourceType::Monitor | SourceType::Window,
                false,
                saved_token.as_deref(),
                PersistMode::ExplicitlyRevoked,
            )
            .await
            .context("portal select_sources request failed")?
            .response()
            .context("portal select_sources denied")?;

        let response = proxy
            .start(&session, None)
            .await
            .context("portal start request failed")?
            .response()
            .context("portal screencast cancelled by user")?;

        if let Some(token) = response.restore_token() {
            save_restore_token(token);
        }

        let stream = response
            .streams()
            .first()
            .context("portal returned zero PipeWire streams")?;
        let node_id = stream.pipe_wire_node_id();
        let pw_fd = proxy
            .open_pipe_wire_remote(&session)
            .await
            .context("portal open_pipe_wire_remote failed")?;

        tracing::info!(node_id, fps, "opened Wayland Portal PipeWire capture stream");
        let gst = GstPipeWirePipeline::start(Some(pw_fd), Some(node_id), fps)?;

        Ok(Self {
            _session: session,
            gst,
        })
    }
}

#[async_trait]
impl FrameSource for PortalPipeWireSource {
    fn backend_name(&self) -> &'static str {
        "portal_pipewire"
    }

    async fn next_frame(&mut self) -> Result<Option<RawRgbFrame>> {
        self.gst.pull_rgb_frame().await
    }
}

/// Steam Deck Gaming Mode (Gamescope) PipeWire 直连抓屏（无桌面 Portal 弹窗）
pub struct GamescopePipeWireSource {
    gst: GstPipeWirePipeline,
}

impl GamescopePipeWireSource {
    pub fn open(fps: u32) -> Result<Self> {
        tracing::info!(fps, "opening Gamescope PipeWire capture stream");
        let gst = GstPipeWirePipeline::start(None, None, fps)?;
        Ok(Self { gst })
    }
}

#[async_trait]
impl FrameSource for GamescopePipeWireSource {
    fn backend_name(&self) -> &'static str {
        "gamescope_pipewire"
    }

    async fn next_frame(&mut self) -> Result<Option<RawRgbFrame>> {
        self.gst.pull_rgb_frame().await
    }
}

fn restore_token_path() -> Option<PathBuf> {
    let dirs = ProjectDirs::from("dev", "gamecompanion", "game-companion")?;
    Some(dirs.data_dir().join("portal_restore_token"))
}

fn load_restore_token() -> Option<String> {
    let path = restore_token_path()?;
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn save_restore_token(token: &str) {
    if let Some(path) = restore_token_path() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, token);
    }
}
