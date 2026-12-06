use std::sync::Arc;

use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use futures_util::StreamExt;
use tokio::sync::mpsc;

const SHORTCUT_ID_PTT: &str = "ptt_talk";

pub struct PortalShortcutHandle {
    bind_tx: mpsc::UnboundedSender<()>,
}

impl PortalShortcutHandle {
    /// 启动 Wayland XDG Desktop Portal GlobalShortcuts 监听（零权限、无需 input 组）
    /// 启动时仅静默读取已有绑定，绝不主动弹打扰窗口；仅当用户显式调用 `request_bind()` 时弹系统绑定框。
    pub fn start<FEvent, FTrigger>(on_event: FEvent, on_trigger_changed: FTrigger) -> Option<Self>
    where
        FEvent: Fn(bool, String) + Send + Sync + 'static,
        FTrigger: Fn(Option<String>) + Send + Sync + 'static,
    {
        let rt = tokio::runtime::Handle::try_current().ok()?;
        let (bind_tx, bind_rx) = mpsc::unbounded_channel();
        let on_event = Arc::new(on_event);
        let on_trigger_changed = Arc::new(on_trigger_changed);

        rt.spawn(async move {
            if let Err(err) = run_portal_loop(bind_rx, on_event, on_trigger_changed).await {
                tracing::debug!(
                    error = %err,
                    "Wayland GlobalShortcuts portal unavailable (expected outside KDE/GNOME/Hyprland Wayland)"
                );
            }
        });

        Some(Self { bind_tx })
    }

    pub fn request_bind(&self) {
        let _ = self.bind_tx.send(());
    }
}

async fn run_portal_loop<FEvent, FTrigger>(
    mut bind_rx: mpsc::UnboundedReceiver<()>,
    on_event: Arc<FEvent>,
    on_trigger_changed: Arc<FTrigger>,
) -> ashpd::Result<()>
where
    FEvent: Fn(bool, String) + Send + Sync + 'static,
    FTrigger: Fn(Option<String>) + Send + Sync + 'static,
{
    let portal = GlobalShortcuts::new().await?;
    let session = portal.create_session().await?;

    let mut current_trigger = String::from("Wayland全局键");

    // 静默查询之前是否已在 KDE/桌面绑定过该快捷键
    if let Ok(req) = portal.list_shortcuts(&session).await {
        if let Ok(listed) = req.response() {
            if let Some(sc) = listed.shortcuts().iter().find(|s| s.id() == SHORTCUT_ID_PTT) {
                let desc = sc.trigger_description().trim().to_string();
                if !desc.is_empty() {
                    current_trigger = desc.clone();
                    on_trigger_changed(Some(desc));
                    tracing::info!(
                        trigger = %current_trigger,
                        "restored existing Wayland GlobalShortcuts PTT binding"
                    );
                }
            }
        }
    }

    let mut activated_stream = portal.receive_activated().await?;
    let mut deactivated_stream = portal.receive_deactivated().await?;
    let mut changed_stream = portal.receive_shortcuts_changed().await?;

    loop {
        tokio::select! {
            Some(()) = bind_rx.recv() => {
                let shortcuts = [
                    NewShortcut::new(
                        SHORTCUT_ID_PTT,
                        "按住或切换：直接对 Game Companion 说话",
                    )
                    .preferred_trigger(Some("F8")),
                ];
                match portal.bind_shortcuts(&session, &shortcuts, None).await {
                    Ok(req) => match req.response() {
                        Ok(bound) => {
                            let desc = bound
                                .shortcuts()
                                .iter()
                                .find(|s| s.id() == SHORTCUT_ID_PTT)
                                .map(|s| s.trigger_description().trim().to_string())
                                .filter(|s| !s.is_empty());
                            if let Some(ref d) = desc {
                                current_trigger = d.clone();
                                tracing::info!(trigger = %d, "bound Wayland GlobalShortcuts PTT key");
                            }
                            on_trigger_changed(desc);
                        }
                        Err(err) => {
                            tracing::info!(error = %err, "user cancelled or failed Wayland GlobalShortcuts bind");
                        }
                    },
                    Err(err) => {
                        tracing::warn!(error = %err, "failed to invoke Wayland GlobalShortcuts bind_shortcuts");
                    }
                }
            }
            Some(act) = activated_stream.next() => {
                if act.shortcut_id() == SHORTCUT_ID_PTT {
                    on_event(true, format!("Portal:{current_trigger}"));
                }
            }
            Some(deact) = deactivated_stream.next() => {
                if deact.shortcut_id() == SHORTCUT_ID_PTT {
                    on_event(false, format!("Portal:{current_trigger}"));
                }
            }
            Some(changed) = changed_stream.next() => {
                let desc = changed
                    .shortcuts()
                    .iter()
                    .find(|s| s.id() == SHORTCUT_ID_PTT)
                    .map(|s| s.trigger_description().trim().to_string())
                    .filter(|s| !s.is_empty());
                if let Some(ref d) = desc {
                    current_trigger = d.clone();
                }
                on_trigger_changed(desc);
            }
            else => break,
        }
    }

    Ok(())
}
