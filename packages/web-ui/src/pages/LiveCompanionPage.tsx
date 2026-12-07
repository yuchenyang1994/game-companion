import { FormEvent, useEffect, useRef, useState } from "react";
import {
  Activity,
  AlertCircle,
  BookOpen,
  Eye,
  EyeOff,
  Gamepad2,
  Keyboard,
  Lock,
  Mic,
  MicOff,
  PictureInPicture2,
  Send,
  Sparkles,
  Square,
  Unlock,
  Volume2,
  VolumeX,
} from "lucide-react";
import { useCompanionStore } from "@game-companion/shared-client";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Separator } from "@/components/ui/separator";
import { CHATTINESS_OPTIONS, FSM_META, PACE_LABELS } from "@/lib/constants";
import { cn } from "@/lib/utils";
import { isTauriDesktop } from "@/tauriBridge";

interface LiveCompanionPageProps {
  onNavigate: (tab: "live" | "games" | "settings", settingsTab?: string) => void;
  overlayVisible: boolean;
  overlayClickThrough: boolean;
  onToggleOverlay: () => void;
  onToggleOverlayClickThrough: () => void;
}

export function LiveCompanionPage({
  onNavigate,
  overlayVisible,
  overlayClickThrough,
  onToggleOverlay,
  onToggleOverlayClickThrough,
}: LiveCompanionPageProps) {
  const {
    state,
    config,
    activity,
    lastError,
    sendCommand,
    setMuted,
    setChattiness,
    setCaptureEnabled,
    setVadEnabled,
    switchGame,
  } = useCompanionStore();

  const [draft, setDraft] = useState("");
  const messagesEndRef = useRef<HTMLDivElement>(null);

  const messages = state?.recent_messages ?? [];
  useEffect(() => {
    messagesEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [messages.length, messages[messages.length - 1]?.text]);

  const handleSend = (e: FormEvent) => {
    e.preventDefault();
    const text = draft.trim();
    if (!text) return;
    sendCommand({ type: "send_text_message", text });
    setDraft("");
  };

  const fsm = state ? FSM_META[state.fsm_state] : FSM_META.idle;
  const capturing = state?.vision?.capturing ?? false;
  const vadEnabled = state?.vad_enabled ?? false;
  const muted = state?.muted ?? false;
  const isMockVlm = !(config?.providers.vlm.api_key_status.has_key ?? false);
  const topKeys = state?.vision?.input.window_summary
    ? Object.entries(state.vision.input.window_summary.key_counts)
        .filter(([, v]) => v > 0)
        .sort((a, b) => b[1] - a[1])
        .slice(0, 6)
    : [];

  return (
    <div className="flex h-full flex-col overflow-hidden">
      {/* 顶部精简状态与常用控制栏 */}
      <header className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b border-border bg-card/60 px-5 py-3">
        <div className="flex flex-wrap items-center gap-2.5">
          <div className="w-52">
            <Select
              value={state?.active_game.id ?? "default"}
              onValueChange={(val) => switchGame(val)}
            >
              <SelectTrigger aria-label="切换当前游戏">
                <span className="flex items-center gap-1.5 truncate">
                  <Gamepad2 className="h-3.5 w-3.5 text-primary shrink-0" />
                  <SelectValue placeholder="选择游戏" />
                </span>
              </SelectTrigger>
              <SelectContent>
                {(state?.games ?? [{ id: "default", display_name: null, notes: "", last_played_at: "" }]).map(
                  (g) => (
                    <SelectItem key={g.id} value={g.id}>
                      {g.display_name ? `${g.display_name} (${g.id})` : g.id}
                    </SelectItem>
                  )
                )}
              </SelectContent>
            </Select>
          </div>

          <Badge variant={fsm.badgeVariant} className="gap-1.5 px-2.5 py-1">
            <span className={cn("h-1.5 w-1.5 rounded-full", fsm.dotClass)} />
            {fsm.label}
          </Badge>

          {state?.ptt_active && (
            <Badge variant="success" className="gap-1 px-2.5 py-1">
              <Mic className="h-3 w-3 animate-pulse" />
              正在收音...
            </Badge>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant={capturing ? "success" : "default"}
            disabled={!state?.agent_connected}
            onClick={() => setCaptureEnabled(!capturing)}
          >
            {capturing ? <Eye className="h-3.5 w-3.5" /> : <EyeOff className="h-3.5 w-3.5" />}
            {capturing ? "看屏中" : "开启看屏"}
          </Button>

          <Button
            size="sm"
            variant={vadEnabled ? "success" : "outline"}
            disabled={!state?.agent_connected}
            onClick={() => setVadEnabled(!vadEnabled)}
            title={vadEnabled ? "关闭常开麦 VAD（改为仅按键说话）" : "开启常开麦 VAD（开口即聊）"}
          >
            {vadEnabled ? <Mic className="h-3.5 w-3.5" /> : <MicOff className="h-3.5 w-3.5" />}
            {vadEnabled ? "VAD 开" : "VAD 关"}
          </Button>

          <Button
            size="sm"
            variant={overlayVisible ? "success" : "outline"}
            onClick={() => onToggleOverlay()}
            title={overlayVisible ? "隐藏透明游戏悬浮窗" : "打开透明游戏悬浮窗 (Overlay)"}
          >
            <PictureInPicture2 className="h-3.5 w-3.5" />
            {overlayVisible ? "悬浮窗已开" : "打开悬浮窗"}
          </Button>

          {isTauriDesktop() && overlayVisible && (
            <Button
              size="sm"
              variant={overlayClickThrough ? "warning" : "outline"}
              onClick={() => onToggleOverlayClickThrough()}
              title={
                overlayClickThrough
                  ? "解锁悬浮窗鼠标穿透（解锁后可拖动位置或点击悬浮窗按钮）"
                  : "开启悬浮窗鼠标穿透（点击直接透传给游戏）"
              }
            >
              {overlayClickThrough ? (
                <Lock className="h-3.5 w-3.5" />
              ) : (
                <Unlock className="h-3.5 w-3.5" />
              )}
              {overlayClickThrough ? "已锁穿透" : "锁穿透"}
            </Button>
          )}

          <Button
            size="sm"
            variant={muted ? "warning" : "outline"}
            onClick={() => setMuted(!muted)}
          >
            {muted ? <VolumeX className="h-3.5 w-3.5" /> : <Volume2 className="h-3.5 w-3.5" />}
            {muted ? "已静音" : "静音"}
          </Button>

          <Button
            size="sm"
            variant="outline"
            onClick={() => sendCommand({ type: "interrupt" })}
            title="立即打断当前思考与语音播报"
          >
            <Square className="h-3 w-3" />
            打断
          </Button>
        </div>
      </header>

      {/* 错误提示条 */}
      {lastError && (
        <div className="mx-5 mt-3 flex items-center gap-2 rounded-lg border border-rose-500/40 bg-rose-950/40 px-3 py-2 text-xs text-rose-200">
          <AlertCircle className="h-3.5 w-3.5 shrink-0" />
          <span className="truncate">{lastError}</span>
        </div>
      )}

      {/* 主内容双栏：左 65% 对话流 + 右 35% 紧凑监控 */}
      <div className="grid min-h-0 flex-1 grid-cols-1 gap-4 p-5 lg:grid-cols-12">
        {/* 左侧：实时对话与攻略播报 */}
        <Card className="flex min-h-0 flex-col lg:col-span-8">
          <div className="flex shrink-0 items-center justify-between gap-2 border-b border-border px-4 py-2.5">
            <div className="flex items-center gap-2">
              <span className="text-xs font-medium text-foreground">实时连麦对话</span>
              {activity && (
                <Badge
                  variant={
                    activity.isError
                      ? "destructive"
                      : activity.kind === "compaction"
                      ? "success"
                      : "default"
                  }
                >
                  {activity.label}
                </Badge>
              )}
            </div>

            <button
              type="button"
              onClick={() => onNavigate("settings", "ai")}
              className="flex items-center gap-1.5 rounded-md px-2 py-0.5 text-[11px] text-muted-foreground transition-colors hover:bg-accent hover:text-foreground cursor-pointer"
              title="点击前往模型与攻略设置"
            >
              <span
                className={cn(
                  "h-1.5 w-1.5 rounded-full",
                  isMockVlm ? "bg-amber-400" : "bg-emerald-400"
                )}
              />
              <span>
                {config?.providers.vlm.model ?? "未连接"}
                {isMockVlm ? " (Mock · 点此配置 Key)" : ""}
              </span>
            </button>
          </div>

          {/* 聊天消息滚动区 */}
          <div className="flex-1 space-y-3 overflow-y-auto px-4 py-4">
            {messages.length === 0 ? (
              <div className="flex h-full flex-col items-center justify-center gap-2 text-center text-muted-foreground">
                <Sparkles className="h-7 w-7 text-primary/60" />
                <p className="text-xs font-medium text-foreground/80">
                  准备好陪你开黑了
                </p>
                <p className="max-w-xs text-[11px] leading-relaxed text-muted-foreground">
                  点击右上角「开启看屏」让我看你的画面，或者直接按住说话键 / 在下方打字聊天。
                </p>
              </div>
            ) : (
              messages.map((msg) => {
                const isUser = msg.role === "user";
                return (
                  <div
                    key={msg.id}
                    className={cn("flex flex-col gap-1", isUser ? "items-end" : "items-start")}
                  >
                    <div
                      className={cn(
                        "max-w-[85%] rounded-2xl px-3.5 py-2.5 text-xs leading-relaxed",
                        isUser
                          ? "rounded-br-sm bg-primary/20 border border-primary/35 text-foreground"
                          : "rounded-bl-sm bg-secondary/70 border border-border text-foreground"
                      )}
                    >
                      <div className="mb-1 flex items-center justify-between gap-3 text-[10px] text-muted-foreground">
                        <span>{isUser ? "你" : "陪玩"}</span>
                        <span>
                          {new Date(msg.timestamp).toLocaleTimeString([], {
                            hour: "2-digit",
                            minute: "2-digit",
                          })}
                        </span>
                      </div>
                      <p className="whitespace-pre-wrap">{msg.text}</p>
                      {msg.guide_markdown && (
                        <div className="mt-2 rounded-lg border border-border bg-background/80 p-2.5 text-[11px] text-zinc-300 whitespace-pre-wrap">
                          {msg.guide_markdown}
                        </div>
                      )}
                    </div>
                  </div>
                );
              })
            )}
            <div ref={messagesEndRef} />
          </div>

          {/* 底部发送与话痨控制栏 */}
          <div className="shrink-0 space-y-2.5 border-t border-border bg-card/80 p-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              {/* 话痨档位 3 选 1 */}
              <div className="inline-flex items-center rounded-lg border border-border bg-background p-0.5">
                {CHATTINESS_OPTIONS.map((opt) => (
                  <button
                    key={opt.value}
                    type="button"
                    title={opt.hint}
                    onClick={() => setChattiness(opt.value)}
                    className={cn(
                      "rounded-md px-2.5 py-1 text-[11px] font-medium transition-colors cursor-pointer",
                      state?.chattiness === opt.value
                        ? "bg-primary/20 text-indigo-200"
                        : "text-muted-foreground hover:text-foreground"
                    )}
                  >
                    {opt.label}
                  </button>
                ))}
              </div>

              <div className="flex items-center gap-2">
                <button
                  type="button"
                  disabled={!state?.agent_connected}
                  onClick={() => setVadEnabled(!vadEnabled)}
                  className={cn(
                    "inline-flex items-center gap-1 rounded-md border px-2 py-1 text-[11px] font-medium transition-colors cursor-pointer disabled:opacity-50",
                    vadEnabled
                      ? "border-emerald-500/45 bg-emerald-500/15 text-emerald-200 hover:bg-emerald-500/25"
                      : "border-border bg-background text-muted-foreground hover:border-zinc-600 hover:text-foreground"
                  )}
                  title={vadEnabled ? "点击关闭常开麦 VAD" : "点击开启常开麦 VAD"}
                >
                  {vadEnabled ? <Mic className="h-3 w-3" /> : <MicOff className="h-3 w-3" />}
                  {vadEnabled ? "常开麦 VAD 开" : "常开麦 VAD 关"}
                </button>

                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={() => sendCommand({ type: "trigger_observation" })}
                >
                  <Sparkles className="h-3 w-3 text-primary" />
                  看一眼屏幕
                </Button>
              </div>
            </div>

            <form onSubmit={handleSend} className="flex gap-2">
              <Input
                value={draft}
                onChange={(e) => setDraft(e.target.value)}
                placeholder="直接打字提问（播报中发送会自动插话，开启看屏时自动带当前画面）..."
                className="h-9 flex-1 text-xs"
              />
              <Button type="submit" size="default" className="h-9 px-4">
                <Send className="h-3.5 w-3.5" />
                发送
              </Button>
            </form>
          </div>
        </Card>

        {/* 右侧：紧凑看屏监控 + 本局记忆速览 */}
        <div className="flex min-h-0 flex-col gap-4 overflow-y-auto lg:col-span-4">
          {/* 看屏与物理节奏卡 */}
          <Card>
            <CardHeader className="pb-2">
              <div className="flex items-center justify-between">
                <CardTitle className="flex items-center gap-1.5 text-xs">
                  <Activity className="h-3.5 w-3.5 text-primary" />
                  实时看屏与操作节奏
                </CardTitle>
                <Badge variant={capturing ? "success" : "outline"}>
                  {state?.vision ? PACE_LABELS[state.vision.local_pace_state] : "未连接"}
                </Badge>
              </div>
            </CardHeader>
            <CardContent className="space-y-3">
              {/* 16:9 画面预览 */}
              <div className="relative aspect-video w-full overflow-hidden rounded-lg border border-border bg-background">
                {state?.vision?.preview_b64 ? (
                  <img
                    src={`data:image/jpeg;base64,${state.vision.preview_b64}`}
                    alt="实时游戏画面预览"
                    className="h-full w-full object-cover"
                  />
                ) : (
                  <div className="flex h-full flex-col items-center justify-center gap-1.5 text-muted-foreground">
                    <EyeOff className="h-5 w-5 opacity-50" />
                    <span className="text-[11px]">
                      {capturing ? "等待画面帧..." : "未开启看屏"}
                    </span>
                  </div>
                )}
                {capturing && state?.vision && state.vision.width > 0 && (
                  <span className="absolute bottom-1.5 right-1.5 rounded bg-black/70 px-1.5 py-0.5 text-[10px] text-zinc-300 backdrop-blur-xs">
                    {state.vision.width}×{state.vision.height}
                  </span>
                )}
              </div>

              {/* 关键物理信号 */}
              <div className="grid grid-cols-3 gap-2 text-center">
                <div className="rounded-lg border border-border bg-background/60 p-2">
                  <div className="text-[10px] text-muted-foreground">帧差动态</div>
                  <div className="mt-0.5 text-xs font-semibold tabular-nums">
                    {state?.vision?.motion_score.toFixed(3) ?? "0.000"}
                  </div>
                </div>
                <div className="rounded-lg border border-border bg-background/60 p-2">
                  <div className="text-[10px] text-muted-foreground">画面停滞</div>
                  <div className="mt-0.5 text-xs font-semibold tabular-nums">
                    {state?.vision?.stagnation_secs ?? 0}s
                  </div>
                </div>
                <div className="rounded-lg border border-border bg-background/60 p-2">
                  <div className="text-[10px] text-muted-foreground">操作频率</div>
                  <div className="mt-0.5 text-xs font-semibold tabular-nums">
                    {state?.vision?.input.available
                      ? `${state.vision.input.events_per_sec}/s`
                      : "纯视觉"}
                  </div>
                </div>
              </div>

              {/* 近 10s 游戏白名单按键胶囊 */}
              <div className="space-y-1.5">
                <div className="flex items-center justify-between text-[11px] text-muted-foreground">
                  <span className="flex items-center gap-1">
                    <Keyboard className="h-3 w-3" />
                    近 10s 操作热词
                  </span>
                  <button
                    type="button"
                    onClick={() => onNavigate("settings", "controls")}
                    className="text-[10px] text-primary hover:underline cursor-pointer"
                  >
                    输入设置
                  </button>
                </div>
                {topKeys.length > 0 ? (
                  <div className="flex flex-wrap gap-1.5">
                    {topKeys.map(([key, count]) => (
                      <Badge key={key} variant="secondary" className="font-mono text-[10px]">
                        {key} · {count}
                      </Badge>
                    ))}
                  </div>
                ) : (
                  <p
                    className="truncate text-[11px] text-muted-foreground/80"
                    title={state?.vision?.input.status_hint}
                  >
                    {state?.vision?.input.status_hint || "插上手柄零权限自动统计"}
                  </p>
                )}
              </div>

              {state?.vision?.last_error && (
                <div className="rounded-md border border-rose-500/35 bg-rose-950/35 px-2.5 py-1.5 text-[11px] text-rose-200">
                  抓屏错误：{state.vision.last_error}
                </div>
              )}
            </CardContent>
          </Card>

          {/* 本局记忆速览卡 */}
          <Card className="flex-1">
            <CardHeader className="pb-2">
              <div className="flex items-center justify-between">
                <CardTitle className="flex items-center gap-1.5 text-xs">
                  <BookOpen className="h-3.5 w-3.5 text-primary" />
                  本局记忆速览
                </CardTitle>
                <button
                  type="button"
                  onClick={() => onNavigate("games")}
                  className="text-[11px] text-primary hover:underline cursor-pointer"
                >
                  查看全部 ({state?.recent_summaries.length ?? 0})
                </button>
              </div>
            </CardHeader>
            <CardContent className="space-y-2.5 text-xs">
              {state?.game_overview ? (
                <p className="line-clamp-5 whitespace-pre-wrap text-[11px] leading-relaxed text-zinc-300">
                  {state.game_overview}
                </p>
              ) : (
                <p className="text-[11px] leading-relaxed text-muted-foreground">
                  对话满一轮阈值后将自动压缩生成 L1 段落摘要与 L2 游戏总览，切换游戏自动隔离记忆。
                </p>
              )}

              <Separator />

              <div className="flex items-center justify-between text-[11px] text-muted-foreground">
                <span>本会话 Token</span>
                <span className="font-mono tabular-nums">
                  {state?.session_input_tokens ?? 0} in / {state?.session_output_tokens ?? 0} out
                </span>
              </div>
            </CardContent>
          </Card>
        </div>
      </div>
    </div>
  );
}
