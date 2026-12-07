import { useEffect, useState } from "react";
import {
  Gamepad2,
  Library,
  MessageSquare,
  PictureInPicture2,
  Settings,
} from "lucide-react";
import { useCompanionStore } from "@game-companion/shared-client";
import { LiveCompanionPage } from "@/pages/LiveCompanionPage";
import { GamesPage } from "@/pages/GamesPage";
import { SettingsPage } from "@/pages/SettingsPage";
import { invokeTauri, isTauriDesktop } from "@/tauriBridge";
import { cn } from "@/lib/utils";

interface OverlayStatus {
  visible: boolean;
  click_through: boolean;
}

type NavTab = "live" | "games" | "settings";

const NAV_ITEMS: { id: NavTab; label: string; icon: typeof MessageSquare }[] = [
  { id: "live", label: "陪玩", icon: MessageSquare },
  { id: "games", label: "游戏库", icon: Library },
  { id: "settings", label: "设置", icon: Settings },
];

export function App() {
  const { serverOrigin, connected, state, connect } = useCompanionStore();
  const [activeTab, setActiveTab] = useState<NavTab>("live");
  const [settingsSubTab, setSettingsSubTab] = useState<string>("ai");
  const [overlayVisible, setOverlayVisible] = useState(false);
  const [overlayClickThrough, setOverlayClickThrough] = useState(false);

  useEffect(() => {
    connect(serverOrigin);
    if (!isTauriDesktop()) return;
    const syncOverlayStatus = () => {
      invokeTauri<OverlayStatus>("get_overlay_status")
        .then((res) => {
          if (res) {
            setOverlayVisible(res.visible);
            setOverlayClickThrough(res.click_through);
          }
        })
        .catch(() => {});
    };
    syncOverlayStatus();
    window.addEventListener("focus", syncOverlayStatus);
    return () => window.removeEventListener("focus", syncOverlayStatus);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const handleToggleOverlay = async () => {
    if (!isTauriDesktop()) {
      window.open(
        `${window.location.origin}/?view=overlay`,
        "_blank",
        "width=480,height=190"
      );
      return;
    }
    const res = await invokeTauri<OverlayStatus>("set_overlay_visible", {
      visible: !overlayVisible,
    });
    if (res) {
      setOverlayVisible(res.visible);
      setOverlayClickThrough(res.click_through);
    }
  };

  const handleToggleOverlayClickThrough = async () => {
    const res = await invokeTauri<OverlayStatus>("set_overlay_click_through", {
      ignore: !overlayClickThrough,
    });
    if (res) {
      setOverlayVisible(res.visible);
      setOverlayClickThrough(res.click_through);
    }
  };

  const handleNavigate = (tab: NavTab, subTab?: string) => {
    if (subTab) {
      setSettingsSubTab(subTab);
    }
    setActiveTab(tab);
  };

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-background text-foreground">
      {/* 左侧紧凑图标导航栏（Discord 风格，把垂直空间完整留给内容区） */}
      <aside className="flex w-[68px] shrink-0 flex-col items-center justify-between border-r border-border bg-card py-3.5">
        <div className="flex flex-col items-center gap-4">
          <div
            className="flex h-9 w-9 items-center justify-center rounded-xl bg-primary/20 text-indigo-300 border border-primary/35"
            title="Game Companion"
          >
            <Gamepad2 className="h-5 w-5" />
          </div>

          <nav className="flex flex-col items-center gap-1.5" aria-label="主导航">
            {NAV_ITEMS.map((item) => {
              const Icon = item.icon;
              const isActive = activeTab === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setActiveTab(item.id)}
                  className={cn(
                    "flex w-13 flex-col items-center gap-1 rounded-lg py-2 text-[10px] font-medium transition-colors cursor-pointer",
                    isActive
                      ? "bg-primary/20 text-indigo-200 border border-primary/35"
                      : "text-muted-foreground hover:bg-accent hover:text-foreground border border-transparent"
                  )}
                >
                  <Icon className="h-4 w-4" />
                  <span>{item.label}</span>
                </button>
              );
            })}
          </nav>
        </div>

        {/* 底部悬浮窗快捷按钮 + 服务端/Agent 状态指示 */}
        <div className="flex flex-col items-center gap-3">
          <button
            type="button"
            onClick={handleToggleOverlay}
            title={overlayVisible ? "隐藏透明悬浮窗" : "打开透明悬浮窗 (Overlay)"}
            className={cn(
              "flex h-9 w-9 items-center justify-center rounded-lg border transition-colors cursor-pointer",
              overlayVisible
                ? "border-emerald-500/45 bg-emerald-500/15 text-emerald-200"
                : "border-border bg-background text-muted-foreground hover:bg-accent hover:text-foreground"
            )}
          >
            <PictureInPicture2 className="h-4 w-4" />
          </button>

          <button
            type="button"
            onClick={() => handleNavigate("settings", "connection")}
            title={
              connected
                ? `服务端已连接 · Agent ${state?.agent_connected ? "在线" : "离线"}`
                : "服务端未连接，点击前往连接设置"
            }
            className="flex flex-col items-center gap-1 text-[9px] text-muted-foreground hover:text-foreground cursor-pointer"
          >
            <span
              className={cn(
                "h-2 w-2 rounded-full",
                connected
                  ? state?.agent_connected
                    ? "bg-emerald-400"
                    : "bg-amber-400"
                  : "bg-rose-500"
              )}
            />
            <span>{connected ? "在线" : "离线"}</span>
          </button>
        </div>
      </aside>

      {/* 主视图内容区 */}
      <main className="min-w-0 flex-1 overflow-hidden">
        {activeTab === "live" && (
          <LiveCompanionPage
            onNavigate={handleNavigate}
            overlayVisible={overlayVisible}
            overlayClickThrough={overlayClickThrough}
            onToggleOverlay={handleToggleOverlay}
            onToggleOverlayClickThrough={handleToggleOverlayClickThrough}
          />
        )}
        {activeTab === "games" && <GamesPage />}
        {activeTab === "settings" && (
          <SettingsPage
            initialTab={settingsSubTab}
            overlayVisible={overlayVisible}
            overlayClickThrough={overlayClickThrough}
            onToggleOverlay={handleToggleOverlay}
            onToggleOverlayClickThrough={handleToggleOverlayClickThrough}
          />
        )}
      </main>
    </div>
  );
}
