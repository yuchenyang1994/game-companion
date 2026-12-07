import { useEffect } from "react";
import { Mic, MicOff } from "lucide-react";
import {
  FsmState,
  LocalPaceState,
  useCompanionStore,
} from "@game-companion/shared-client";
import { invokeTauri, isTauriDesktop } from "./tauriBridge";

const FSM_META: Record<
  FsmState,
  { label: string; dot: string; text: string }
> = {
  idle: { label: "待机", dot: "bg-zinc-400", text: "text-zinc-300" },
  observing: { label: "观察中", dot: "bg-emerald-400", text: "text-emerald-300" },
  combat_muted: { label: "激战静音", dot: "bg-rose-500", text: "text-rose-300" },
  cutscene_muted: { label: "播片静音", dot: "bg-amber-400", text: "text-amber-300" },
  listening: {
    label: "正在听你说",
    dot: "bg-emerald-400 animate-ping",
    text: "text-emerald-200",
  },
  thinking: {
    label: "思考中",
    dot: "bg-violet-400 animate-pulse",
    text: "text-violet-200",
  },
  speaking: {
    label: "播报中",
    dot: "bg-indigo-400 animate-pulse",
    text: "text-indigo-200",
  },
};

const PACE_BADGE: Partial<Record<LocalPaceState, string>> = {
  combat_muted: "激战中·免打扰",
  cutscene_muted: "播片中·免打扰",
  menu_thinking: "菜单思考",
  afk: "离席",
};

export function OverlayView() {
  const { serverOrigin, connected, state, activity, connect, setVadEnabled } =
    useCompanionStore();

  useEffect(() => {
    document.documentElement.classList.add("overlay-mode");
    connect(serverOrigin);
    return () => {
      document.documentElement.classList.remove("overlay-mode");
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const fsm: FsmState = state?.ptt_active
    ? "listening"
    : state?.fsm_state ?? "idle";
  const meta = FSM_META[fsm];
  const paceNote = state?.vision
    ? PACE_BADGE[state.vision.local_pace_state]
    : undefined;

  const latestAssistant = [...(state?.recent_messages ?? [])]
    .reverse()
    .find((m) => m.role === "assistant");
  const activeGame =
    state?.active_game.display_name || state?.active_game.id || "default";

  const isQuietIdle =
    fsm === "observing" && !activity && !state?.ptt_active && !latestAssistant;
  const vadEnabled = state?.vad_enabled ?? false;

  return (
    <div className="w-screen h-screen p-2 flex flex-col justify-start bg-transparent">
      <div
        className={`group rounded-xl border border-white/15 bg-zinc-950/78 backdrop-blur-md shadow-xl px-3.5 py-2.5 flex flex-col gap-2 transition-opacity duration-300 ${
          isQuietIdle ? "opacity-75 hover:opacity-100" : "opacity-95"
        }`}
      >
        {/* 顶部状态栏（左侧可拖拽，右侧快捷按钮不冲突） */}
        <div className="flex items-center justify-between gap-2">
          <div
            data-tauri-drag-region
            className="flex flex-1 items-center gap-2 min-w-0 text-xs cursor-move"
          >
            <span className="relative flex h-2.5 w-2.5 shrink-0">
              <span
                className={`inline-flex h-2.5 w-2.5 rounded-full ${
                  connected ? meta.dot : "bg-rose-500"
                }`}
              />
            </span>
            <span className={`font-semibold ${meta.text}`}>
              {connected ? meta.label : "未连接"}
            </span>
            {state?.muted && (
              <span className="px-1.5 py-0.5 rounded bg-amber-500/20 text-amber-200 text-[10px] border border-amber-500/30">
                已静音
              </span>
            )}
            {paceNote && (
              <span className="px-1.5 py-0.5 rounded bg-zinc-800/90 text-zinc-300 text-[10px] border border-zinc-700/70">
                {paceNote}
              </span>
            )}
            <span className="text-[11px] text-zinc-400 truncate">
              · {activeGame}
            </span>
          </div>

          <div className="flex items-center gap-1 shrink-0">
            <button
              type="button"
              disabled={!state?.agent_connected}
              title={vadEnabled ? "关闭常开麦 VAD" : "开启常开麦 VAD"}
              onClick={() => setVadEnabled(!vadEnabled)}
              className={`inline-flex items-center gap-1 text-[10px] px-1.5 py-0.5 rounded border transition-colors cursor-pointer disabled:opacity-40 ${
                vadEnabled
                  ? "bg-emerald-500/25 border-emerald-400/50 text-emerald-200 hover:bg-emerald-500/35"
                  : "bg-zinc-800/85 border-zinc-700 text-zinc-400 hover:text-zinc-100 hover:bg-zinc-700/90"
              }`}
            >
              {vadEnabled ? (
                <Mic className="h-2.5 w-2.5" />
              ) : (
                <MicOff className="h-2.5 w-2.5" />
              )}
              <span>{vadEnabled ? "VAD 开" : "VAD 关"}</span>
            </button>

            {isTauriDesktop() && (
              <div className="flex items-center gap-1 opacity-0 group-hover:opacity-100 transition-opacity shrink-0">
                <button
                  type="button"
                  title="开启点击穿透（回到主窗口可随时解锁）"
                  onClick={() =>
                    invokeTauri("set_overlay_click_through", { ignore: true })
                  }
                  className="text-[10px] px-1.5 py-0.5 rounded bg-zinc-800/90 hover:bg-indigo-600 text-zinc-200 border border-zinc-700 cursor-pointer"
                >
                  锁穿透
                </button>
                <button
                  type="button"
                  title="隐藏浮窗"
                  onClick={() =>
                    invokeTauri("set_overlay_visible", { visible: false })
                  }
                  className="text-[10px] px-1.5 py-0.5 rounded bg-zinc-800/90 hover:bg-rose-600 text-zinc-200 border border-zinc-700 cursor-pointer"
                >
                  ×
                </button>
              </div>
            )}
          </div>
        </div>

        {/* 工具调用 / 自动压缩提示条 */}
        {activity && (
          <div className="text-[11px] text-indigo-200 bg-indigo-950/70 border border-indigo-700/50 rounded px-2 py-1 truncate">
            {activity.label}
          </div>
        )}

        {/* 最新流式 AI 字幕 */}
        <div className="text-[13px] leading-snug text-zinc-100 drop-shadow-[0_1px_2px_rgba(0,0,0,0.9)] line-clamp-3 whitespace-pre-wrap">
          {latestAssistant?.text ||
            (state?.ptt_active
              ? "正在收音，松开按键立即识别..."
              : "随时按快捷键说话，或等我在合适时机搭话")}
        </div>
      </div>
    </div>
  );
}
