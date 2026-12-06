import { FormEvent, useEffect, useState } from "react";
import {
  CheckCircle2,
  Cpu,
  ExternalLink,
  Gamepad2,
  Globe,
  Keyboard,
  Mic,
  PictureInPicture2,
  RefreshCw,
  Save,
  ShieldCheck,
  Trash2,
  Volume2,
} from "lucide-react";
import { useCompanionStore } from "@game-companion/shared-client";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Separator } from "@/components/ui/separator";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { GAMEPAD_PRESETS, KEYBOARD_PRESETS } from "@/lib/constants";
import { isTauriDesktop } from "@/tauriBridge";

const UNBOUND_SENTINEL = "__none__";

interface SettingsPageProps {
  initialTab?: string;
  overlayVisible: boolean;
  overlayClickThrough: boolean;
  onToggleOverlay: () => void;
  onToggleOverlayClickThrough: () => void;
}

export function SettingsPage({
  initialTab = "ai",
  overlayVisible,
  overlayClickThrough,
  onToggleOverlay,
  onToggleOverlayClickThrough,
}: SettingsPageProps) {
  const {
    serverOrigin,
    connected,
    state,
    config,
    capturingHotkeyTarget,
    connect,
    setVadEnabled,
    updatePttConfig,
    startHotkeyCapture,
    bindWaylandShortcut,
    setPrivilegedInputEnabled,
    saveProviders,
  } = useCompanionStore();

  const [tab, setTab] = useState(initialTab);
  useEffect(() => {
    setTab(initialTab);
  }, [initialTab]);

  // Providers 表单状态
  const [vlmModel, setVlmModel] = useState("");
  const [vlmBaseUrl, setVlmBaseUrl] = useState("");
  const [vlmApiKey, setVlmApiKey] = useState("");

  const [searchKind, setSearchKind] = useState("disabled");
  const [searchBaseUrl, setSearchBaseUrl] = useState("");
  const [searchApiKey, setSearchApiKey] = useState("");

  const [sttKind, setSttKind] = useState("local_sherpa");
  const [sttModelOrDir, setSttModelOrDir] = useState("");
  const [sttEndpoint, setSttEndpoint] = useState("");
  const [sttApiKey, setSttApiKey] = useState("");

  const [ttsKind, setTtsKind] = useState("local_sherpa");
  const [ttsModelOrDir, setTtsModelOrDir] = useState("");
  const [ttsEndpoint, setTtsEndpoint] = useState("");
  const [ttsVoice, setTtsVoice] = useState("");
  const [ttsApiKey, setTtsApiKey] = useState("");

  const [originInput, setOriginInput] = useState(serverOrigin);
  const [saving, setSaving] = useState(false);
  const [saveNotice, setSaveNotice] = useState<string | null>(null);

  useEffect(() => {
    if (!config) return;
    setVlmModel(config.providers.vlm.model);
    setVlmBaseUrl(config.providers.vlm.base_url ?? "");
    setSearchKind(config.providers.search.kind || "disabled");
    setSearchBaseUrl(config.providers.search.base_url ?? "");
    setSttKind(config.providers.stt.kind || "local_sherpa");
    setSttModelOrDir(config.providers.stt.model_dir ?? "");
    setSttEndpoint(config.providers.stt.endpoint ?? "");
    setTtsKind(config.providers.tts.kind || "local_sherpa");
    setTtsModelOrDir(config.providers.tts.model_dir ?? "");
    setTtsEndpoint(config.providers.tts.endpoint ?? "");
    setTtsVoice(config.providers.tts.voice ?? "");
  }, [config]);

  const handleSaveProviders = async (clearStoredKeys = false) => {
    if (!config) return;
    setSaving(true);
    try {
      const p = config.providers;
      await saveProviders({
        stt: {
          kind: sttKind,
          model_dir: sttModelOrDir.trim() ? sttModelOrDir.trim() : null,
          endpoint: sttEndpoint.trim() ? sttEndpoint.trim() : null,
          api_key_env: p.stt.api_key_env,
          api_key: clearStoredKeys ? "" : sttApiKey.trim() ? sttApiKey.trim() : undefined,
          num_threads: p.stt.num_threads,
        },
        tts: {
          kind: ttsKind,
          model_dir: ttsModelOrDir.trim() ? ttsModelOrDir.trim() : null,
          voice: ttsVoice.trim() ? ttsVoice.trim() : null,
          endpoint: ttsEndpoint.trim() ? ttsEndpoint.trim() : null,
          api_key_env: p.tts.api_key_env,
          api_key: clearStoredKeys ? "" : ttsApiKey.trim() ? ttsApiKey.trim() : undefined,
          num_threads: p.tts.num_threads,
        },
        vlm: {
          model: vlmModel.trim() || p.vlm.model,
          adapter: p.vlm.adapter,
          base_url: vlmBaseUrl.trim() ? vlmBaseUrl.trim() : null,
          api_key_env: p.vlm.api_key_env,
          api_key: clearStoredKeys ? "" : vlmApiKey.trim() ? vlmApiKey.trim() : undefined,
          compaction_model: p.vlm.compaction_model,
          keep_recent_image_turns: p.vlm.keep_recent_image_turns,
          max_messages_before_compact: p.vlm.max_messages_before_compact,
          max_l1_summaries_before_rollup: p.vlm.max_l1_summaries_before_rollup,
        },
        search: {
          kind: searchKind,
          base_url: searchBaseUrl.trim() ? searchBaseUrl.trim() : null,
          api_key_env: p.search.api_key_env,
          api_key: clearStoredKeys ? "" : searchApiKey.trim() ? searchApiKey.trim() : undefined,
        },
      });
      setVlmApiKey("");
      setSttApiKey("");
      setTtsApiKey("");
      setSearchApiKey("");
      setSaveNotice(
        clearStoredKeys ? "已清除本地 Key（回退环境变量）" : "已保存至本地 SQLite 并热生效"
      );
      setTimeout(() => setSaveNotice(null), 2800);
    } finally {
      setSaving(false);
    }
  };

  const handleReconnect = (e: FormEvent) => {
    e.preventDefault();
    if (!originInput.trim()) return;
    connect(originInput.trim());
  };

  const ptt = state?.ptt_config;
  const kbValue = ptt?.keyboard_key?.linux_code
    ? String(ptt.keyboard_key.linux_code)
    : UNBOUND_SENTINEL;
  const gpValue = ptt?.gamepad_button?.linux_code
    ? String(ptt.gamepad_button.linux_code)
    : UNBOUND_SENTINEL;

  const customKbOption =
    ptt?.keyboard_key &&
    ptt.keyboard_key.linux_code != null &&
    !KEYBOARD_PRESETS.some((k) => k.linux_code === ptt.keyboard_key?.linux_code)
      ? ptt.keyboard_key
      : null;

  const customGpOption =
    ptt?.gamepad_button &&
    ptt.gamepad_button.linux_code != null &&
    !GAMEPAD_PRESETS.some((g) => g.linux_code === ptt.gamepad_button?.linux_code)
      ? ptt.gamepad_button
      : null;

  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mx-auto max-w-4xl space-y-5">
        {/* 页头 + 统一保存操作 */}
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="text-base font-semibold tracking-tight">系统设置</h2>
            <p className="mt-0.5 text-xs text-muted-foreground">
              所有配置持久化至本地 SQLite（0600 权限），保存后实时热生效，无需重启。
            </p>
          </div>
          <div className="flex items-center gap-2">
            {saveNotice && (
              <Badge variant="success" className="gap-1 py-1">
                <CheckCircle2 className="h-3 w-3" />
                {saveNotice}
              </Badge>
            )}
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={!config || saving}
              onClick={() => handleSaveProviders(true)}
              title="清除 SQLite 中存储的明文 API Key，改用系统环境变量"
            >
              <Trash2 className="h-3.5 w-3.5" />
              清除本地 Key
            </Button>
            <Button
              type="button"
              size="default"
              disabled={!config || saving}
              onClick={() => handleSaveProviders(false)}
            >
              <Save className="h-3.5 w-3.5" />
              {saving ? "保存中..." : "保存并热生效"}
            </Button>
          </div>
        </div>

        <Tabs value={tab} onValueChange={setTab} className="w-full">
          <TabsList className="grid w-full grid-cols-4">
            <TabsTrigger value="ai">
              <Cpu className="h-3.5 w-3.5" />
              AI 与攻略
            </TabsTrigger>
            <TabsTrigger value="voice">
              <Volume2 className="h-3.5 w-3.5" />
              语音 (STT / TTS)
            </TabsTrigger>
            <TabsTrigger value="controls">
              <Keyboard className="h-3.5 w-3.5" />
              控制与输入
            </TabsTrigger>
            <TabsTrigger value="connection">
              <Globe className="h-3.5 w-3.5" />
              连接与悬浮窗
            </TabsTrigger>
          </TabsList>

          {/* Tab 1: AI 模型与攻略搜索 */}
          <TabsContent value="ai" className="space-y-4">
            <Card>
              <CardHeader>
                <div className="flex items-center justify-between gap-2">
                  <div>
                    <CardTitle>多模态视觉大模型（VLM）</CardTitle>
                    <CardDescription className="mt-1">
                      基于 genai 原生支持 Gemini / DeepSeek / 通义千问 / Ollama 以及任意 OpenAI 兼容网关。
                    </CardDescription>
                  </div>
                  <Badge
                    variant={config?.providers.vlm.api_key_status.has_key ? "success" : "warning"}
                  >
                    {config?.providers.vlm.api_key_status.has_key
                      ? `${config.providers.vlm.api_key_status.masked} (${config.providers.vlm.api_key_status.source})`
                      : "未配置 Key (Mock)"}
                  </Badge>
                </div>
              </CardHeader>
              <CardContent className="grid grid-cols-1 gap-4 md:grid-cols-3">
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">模型名称</label>
                  <Input
                    value={vlmModel}
                    onChange={(e) => setVlmModel(e.target.value)}
                    placeholder="如 gemini-2.5-flash / ollama::qwen2.5vl:7b"
                  />
                </div>
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">
                    自定义 Base URL（可选）
                  </label>
                  <Input
                    value={vlmBaseUrl}
                    onChange={(e) => setVlmBaseUrl(e.target.value)}
                    placeholder="如 https://openrouter.ai/api/v1/"
                  />
                </div>
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">
                    API Key（不修改请留空）
                  </label>
                  <Input
                    type="password"
                    value={vlmApiKey}
                    onChange={(e) => setVlmApiKey(e.target.value)}
                    placeholder="输入新 Key（留空保持当前）"
                  />
                </div>
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <div className="flex items-center justify-between gap-2">
                  <div>
                    <CardTitle>联网查攻略搜索（Search Provider）</CardTitle>
                    <CardDescription className="mt-1">
                      卡关或你追问机制时由 Agent 自动调用 search_game_guide 与 read_guide_page，遵守防剧透约束。
                    </CardDescription>
                  </div>
                  <Badge
                    variant={
                      searchKind === "disabled"
                        ? "outline"
                        : config?.providers.search.api_key_status.has_key ||
                          searchKind === "searxng"
                        ? "success"
                        : "warning"
                    }
                  >
                    {searchKind === "disabled"
                      ? "已关闭"
                      : `${searchKind} · Key:${config?.providers.search.api_key_status.source ?? "none"}`}
                  </Badge>
                </div>
              </CardHeader>
              <CardContent className="grid grid-cols-1 gap-4 md:grid-cols-3">
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">搜索引擎后端</label>
                  <Select value={searchKind} onValueChange={setSearchKind}>
                    <SelectTrigger>
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="disabled">关闭联网查攻略</SelectItem>
                      <SelectItem value="tavily">Tavily（推荐 · 免费 1000 次/月）</SelectItem>
                      <SelectItem value="searxng">SearXNG（本机 / NAS 自建免费）</SelectItem>
                      <SelectItem value="brave">Brave Search（免费 2000 次/月）</SelectItem>
                      <SelectItem value="bocha">博查 Bocha（国内直连中文站强）</SelectItem>
                    </SelectContent>
                  </Select>
                </div>
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">
                    {searchKind === "searxng" ? "SearXNG 服务地址" : "自定义 Base URL（可选）"}
                  </label>
                  <Input
                    value={searchBaseUrl}
                    onChange={(e) => setSearchBaseUrl(e.target.value)}
                    placeholder={
                      searchKind === "searxng"
                        ? "http://127.0.0.1:8080"
                        : "默认走官方地址，可留空"
                    }
                  />
                </div>
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">
                    Search API Key（不改留空）
                  </label>
                  <Input
                    type="password"
                    value={searchApiKey}
                    onChange={(e) => setSearchApiKey(e.target.value)}
                    placeholder={`当前来源: ${config?.providers.search.api_key_status.source ?? "none"}`}
                  />
                </div>
              </CardContent>
            </Card>
          </TabsContent>

          {/* Tab 2: 语音 STT & TTS */}
          <TabsContent value="voice" className="space-y-4">
            <Card>
              <CardHeader>
                <CardTitle>语音识别（STT）</CardTitle>
                <CardDescription>
                  默认走本地 sherpa-onnx SenseVoice-Small int8（零云端费用 + 情绪识别），可随时热切云端 OpenAI 兼容 ASR。
                </CardDescription>
              </CardHeader>
              <CardContent className="grid grid-cols-1 gap-4 md:grid-cols-2">
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">识别引擎</label>
                  <Select value={sttKind} onValueChange={setSttKind}>
                    <SelectTrigger>
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="local_sherpa">本地 sherpa-onnx (SenseVoice)</SelectItem>
                      <SelectItem value="cloud_openai_compat">云端 OpenAI 兼容 ASR</SelectItem>
                      <SelectItem value="disabled">关闭语音识别</SelectItem>
                    </SelectContent>
                  </Select>
                </div>
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">
                    {sttKind === "local_sherpa" ? "本地模型目录" : "云端模型名"}
                  </label>
                  <Input
                    value={sttModelOrDir}
                    onChange={(e) => setSttModelOrDir(e.target.value)}
                    placeholder="~/.local/share/game-companion/models/sense-voice-int8"
                  />
                </div>
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">
                    云端 Base URL（本地模式留空）
                  </label>
                  <Input
                    value={sttEndpoint}
                    onChange={(e) => setSttEndpoint(e.target.value)}
                    placeholder="如 https://api.siliconflow.cn/v1"
                  />
                </div>
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">
                    STT API Key（本地模式留空）
                  </label>
                  <Input
                    type="password"
                    value={sttApiKey}
                    onChange={(e) => setSttApiKey(e.target.value)}
                    placeholder={`当前来源: ${config?.providers.stt.api_key_status.source ?? "none"}`}
                  />
                </div>
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <CardTitle>语音合成（TTS）</CardTitle>
                <CardDescription>
                  支持本地 sherpa-onnx（Matcha-TTS / Kokoro / VITS）按句流式合成与 &lt;10ms 打断，也可热切云端 TTS。
                </CardDescription>
              </CardHeader>
              <CardContent className="grid grid-cols-1 gap-4 md:grid-cols-2">
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">合成引擎</label>
                  <Select value={ttsKind} onValueChange={setTtsKind}>
                    <SelectTrigger>
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="local_sherpa">本地 sherpa-onnx (Matcha / Kokoro)</SelectItem>
                      <SelectItem value="cloud_openai_compat">云端 OpenAI 兼容 TTS</SelectItem>
                      <SelectItem value="disabled">关闭语音播报（仅文字）</SelectItem>
                    </SelectContent>
                  </Select>
                </div>
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">
                    {ttsKind === "local_sherpa" ? "本地模型目录" : "云端模型名"}
                  </label>
                  <Input
                    value={ttsModelOrDir}
                    onChange={(e) => setTtsModelOrDir(e.target.value)}
                    placeholder="~/.local/share/game-companion/models/matcha-icefall-zh-en"
                  />
                </div>
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">音色 / Speaker ID</label>
                  <Input
                    value={ttsVoice}
                    onChange={(e) => setTtsVoice(e.target.value)}
                    placeholder="本地填数字 ID 如 0；云端填 alloy 等"
                  />
                </div>
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">
                    云端 Base URL / API Key
                  </label>
                  <div className="grid grid-cols-2 gap-2">
                    <Input
                      value={ttsEndpoint}
                      onChange={(e) => setTtsEndpoint(e.target.value)}
                      placeholder="云端 Endpoint"
                    />
                    <Input
                      type="password"
                      value={ttsApiKey}
                      onChange={(e) => setTtsApiKey(e.target.value)}
                      placeholder={`Key (${config?.providers.tts.api_key_status.source ?? "none"})`}
                    />
                  </div>
                </div>
              </CardContent>
            </Card>

            <Card>
              <CardContent className="flex items-center justify-between gap-4 py-4">
                <div className="space-y-0.5">
                  <div className="flex items-center gap-1.5 text-xs font-medium text-foreground">
                    <Mic className="h-3.5 w-3.5 text-primary" />
                    常开麦自动人声检测（VAD）
                  </div>
                  <p className="text-[11px] text-muted-foreground">
                    戴耳麦时开启后无需按键、开口即聊且可随时打断 AI 播报；外放建议关闭并使用下方快捷键说话。
                  </p>
                </div>
                <Switch
                  checked={state?.vad_enabled ?? false}
                  disabled={!state?.agent_connected}
                  onCheckedChange={(checked) => setVadEnabled(checked)}
                />
              </CardContent>
            </Card>
          </TabsContent>

          {/* Tab 3: 控制与输入 */}
          <TabsContent value="controls" className="space-y-4">
            <Card>
              <CardHeader>
                <div className="flex items-center justify-between">
                  <div>
                    <CardTitle>自定义直接说话按键（Push-to-Talk）</CardTitle>
                    <CardDescription className="mt-1">
                      支持键盘 + 手柄双绑定；Linux KDE Wayland 推荐使用下方零权限 GlobalShortcuts 绑定。
                    </CardDescription>
                  </div>
                  {ptt && (
                    <Switch
                      checked={ptt.enabled}
                      onCheckedChange={(enabled) => updatePttConfig({ ...ptt, enabled })}
                    />
                  )}
                </div>
              </CardHeader>
              {ptt && (
                <CardContent className="space-y-4">
                  {/* 触发方式 */}
                  <div className="flex items-center justify-between gap-4">
                    <div>
                      <div className="text-xs font-medium text-foreground">触发模式</div>
                      <p className="text-[11px] text-muted-foreground">
                        按住说话更防误触；切换模式适合手柄按键。
                      </p>
                    </div>
                    <div className="inline-flex rounded-lg border border-border bg-background p-0.5">
                      <button
                        type="button"
                        onClick={() => updatePttConfig({ ...ptt, mode: "hold" })}
                        className={`rounded-md px-3 py-1 text-xs font-medium cursor-pointer transition-colors ${
                          ptt.mode === "hold"
                            ? "bg-primary/20 text-indigo-200"
                            : "text-muted-foreground hover:text-foreground"
                        }`}
                      >
                        按住说话 (Hold)
                      </button>
                      <button
                        type="button"
                        onClick={() => updatePttConfig({ ...ptt, mode: "toggle" })}
                        className={`rounded-md px-3 py-1 text-xs font-medium cursor-pointer transition-colors ${
                          ptt.mode === "toggle"
                            ? "bg-primary/20 text-indigo-200"
                            : "text-muted-foreground hover:text-foreground"
                        }`}
                      >
                        按一下开关 (Toggle)
                      </button>
                    </div>
                  </div>

                  <Separator />

                  {/* Wayland 零权限绑定 */}
                  <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-primary/30 bg-primary/[0.06] p-3">
                    <div className="space-y-0.5">
                      <div className="flex items-center gap-1.5 text-xs font-medium text-foreground">
                        <ShieldCheck className="h-3.5 w-3.5 text-primary" />
                        Wayland 零权限全局快捷键（推荐 KDE / GNOME）
                      </div>
                      <p className="text-[11px] text-muted-foreground">
                        走 XDG Desktop Portal 原生授权，无需 input 组、全屏游戏内随时生效。
                      </p>
                    </div>
                    <Button
                      type="button"
                      size="sm"
                      variant={
                        state?.vision?.input.portal_shortcut_trigger ? "success" : "default"
                      }
                      disabled={!state?.agent_connected}
                      onClick={() => bindWaylandShortcut()}
                    >
                      {state?.vision?.input.portal_shortcut_trigger
                        ? `已绑定：${state.vision.input.portal_shortcut_trigger}（重绑）`
                        : "调起系统绑定窗"}
                    </Button>
                  </div>

                  {/* 键盘/鼠标侧键 + 手柄预设选择 */}
                  <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
                    <div className="space-y-1.5">
                      <label className="flex items-center gap-1.5 text-xs font-medium text-foreground">
                        <Keyboard className="h-3.5 w-3.5 text-muted-foreground" />
                        键盘 / 鼠标侧键（evdev）
                      </label>
                      <div className="flex gap-2">
                        <Select
                          value={kbValue}
                          onValueChange={(val) => {
                            if (val === UNBOUND_SENTINEL) {
                              updatePttConfig({ ...ptt, keyboard_key: null });
                              return;
                            }
                            const code = Number(val);
                            const preset =
                              KEYBOARD_PRESETS.find((k) => k.linux_code === code) ??
                              customKbOption;
                            updatePttConfig({ ...ptt, keyboard_key: preset ?? null });
                          }}
                        >
                          <SelectTrigger className="flex-1">
                            <SelectValue placeholder="未绑定" />
                          </SelectTrigger>
                          <SelectContent>
                            <SelectItem value={UNBOUND_SENTINEL}>未绑定</SelectItem>
                            {customKbOption && (
                              <SelectItem value={String(customKbOption.linux_code)}>
                                {customKbOption.label}
                              </SelectItem>
                            )}
                            {KEYBOARD_PRESETS.map((k) => (
                              <SelectItem key={k.label} value={String(k.linux_code)}>
                                {k.label}
                              </SelectItem>
                            ))}
                          </SelectContent>
                        </Select>
                        <Button
                          type="button"
                          variant="outline"
                          onClick={() => startHotkeyCapture("keyboard")}
                        >
                          {capturingHotkeyTarget === "keyboard" ? "请按键..." : "录制"}
                        </Button>
                      </div>
                    </div>

                    <div className="space-y-1.5">
                      <label className="flex items-center gap-1.5 text-xs font-medium text-foreground">
                        <Gamepad2 className="h-3.5 w-3.5 text-muted-foreground" />
                        手柄按键（零权限热插拔）
                      </label>
                      <div className="flex gap-2">
                        <Select
                          value={gpValue}
                          onValueChange={(val) => {
                            if (val === UNBOUND_SENTINEL) {
                              updatePttConfig({ ...ptt, gamepad_button: null });
                              return;
                            }
                            const code = Number(val);
                            const preset =
                              GAMEPAD_PRESETS.find((g) => g.linux_code === code) ??
                              customGpOption;
                            updatePttConfig({ ...ptt, gamepad_button: preset ?? null });
                          }}
                        >
                          <SelectTrigger className="flex-1">
                            <SelectValue placeholder="未绑定" />
                          </SelectTrigger>
                          <SelectContent>
                            <SelectItem value={UNBOUND_SENTINEL}>未绑定</SelectItem>
                            {customGpOption && (
                              <SelectItem value={String(customGpOption.linux_code)}>
                                {customGpOption.label}
                              </SelectItem>
                            )}
                            {GAMEPAD_PRESETS.map((g) => (
                              <SelectItem key={g.label} value={String(g.linux_code)}>
                                {g.label}
                              </SelectItem>
                            ))}
                          </SelectContent>
                        </Select>
                        <Button
                          type="button"
                          variant="outline"
                          onClick={() => startHotkeyCapture("gamepad")}
                        >
                          {capturingHotkeyTarget === "gamepad" ? "请按手柄..." : "录制"}
                        </Button>
                      </div>
                    </div>
                  </div>
                </CardContent>
              )}
            </Card>

            {/* Polkit 临时只读键鼠统计 */}
            <Card>
              <CardContent className="flex items-center justify-between gap-4 py-4">
                <div className="space-y-1">
                  <div className="flex items-center gap-2 text-xs font-medium text-foreground">
                    <ShieldCheck className="h-3.5 w-3.5 text-primary" />
                    Linux 临时键鼠节奏统计（Polkit / pkexec）
                    {state?.vision?.input.privileged_helper_active && (
                      <Badge variant="success">运行中</Badge>
                    )}
                  </div>
                  <p className="text-[11px] leading-relaxed text-muted-foreground">
                    手柄默认零权限自动统计；仅当你用键鼠玩且希望把 10 秒游戏操作频率发给门控时才需开启。
                    开启时会弹系统授权框拉起极简只读计数小进程，仅传输白名单游戏按键计数、绝不记录打字序列，关闭软件即刻自动销毁。
                  </p>
                  {state?.vision?.input.status_hint && (
                    <p className="text-[11px] text-indigo-300">
                      当前状态：{state.vision.input.status_hint}
                    </p>
                  )}
                </div>
                <Switch
                  checked={state?.vision?.input.privileged_helper_active ?? false}
                  disabled={!state?.agent_connected}
                  onCheckedChange={(checked) => setPrivilegedInputEnabled(checked)}
                />
              </CardContent>
            </Card>
          </TabsContent>

          {/* Tab 4: 连接与悬浮窗 */}
          <TabsContent value="connection" className="space-y-4">
            <Card>
              <CardHeader>
                <div className="flex items-center justify-between">
                  <div>
                    <CardTitle>服务端连接（本机 / 局域网 PC / NAS）</CardTitle>
                    <CardDescription className="mt-1">
                      支持将推理服务端部署在局域网 PC 或 NAS 上，桌面端或 Steam Deck 远程直连控制。
                    </CardDescription>
                  </div>
                  <Badge variant={connected ? "success" : "destructive"}>
                    {connected ? "已连接" : "未连接"}
                  </Badge>
                </div>
              </CardHeader>
              <CardContent>
                <form onSubmit={handleReconnect} className="flex gap-2">
                  <Input
                    value={originInput}
                    onChange={(e) => setOriginInput(e.target.value)}
                    placeholder="http://127.0.0.1:38420"
                    className="flex-1 font-mono"
                  />
                  <Button type="submit" variant="outline">
                    <RefreshCw className="h-3.5 w-3.5" />
                    连接
                  </Button>
                </form>
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <CardTitle className="flex items-center gap-1.5">
                  <PictureInPicture2 className="h-4 w-4 text-primary" />
                  透明游戏悬浮窗（Overlay HUD）
                </CardTitle>
                <CardDescription>
                  置顶透明小窗，仅展示当前 FSM 状态与最新一句话字幕，不注入游戏进程、不触发反作弊。
                </CardDescription>
              </CardHeader>
              <CardContent className="space-y-4">
                {isTauriDesktop() ? (
                  <>
                    <div className="flex items-center justify-between">
                      <div>
                        <div className="text-xs font-medium text-foreground">显示透明悬浮窗</div>
                        <p className="text-[11px] text-muted-foreground">
                          开启后在屏幕角落常驻显示状态与字幕，可拖动位置。
                        </p>
                      </div>
                      <Switch
                        checked={overlayVisible}
                        onCheckedChange={() => onToggleOverlay()}
                      />
                    </div>
                    <Separator />
                    <div className="flex items-center justify-between">
                      <div>
                        <div className="text-xs font-medium text-foreground">
                          鼠标穿透（Click-Through）
                        </div>
                        <p className="text-[11px] text-muted-foreground">
                          开启后点击悬浮窗区域会直接穿透给底层游戏，不抢焦点；关闭后可拖动调整位置。
                        </p>
                      </div>
                      <Switch
                        checked={overlayClickThrough}
                        disabled={!overlayVisible}
                        onCheckedChange={() => onToggleOverlayClickThrough()}
                      />
                    </div>
                  </>
                ) : (
                  <div className="flex items-center justify-between">
                    <p className="text-xs text-muted-foreground">
                      当前为浏览器模式，可打开独立小窗口模拟悬浮窗效果。
                    </p>
                    <Button type="button" variant="outline" onClick={onToggleOverlay}>
                      <ExternalLink className="h-3.5 w-3.5" />
                      打开 Overlay 窗口
                    </Button>
                  </div>
                )}
              </CardContent>
            </Card>
          </TabsContent>
        </Tabs>
      </div>
    </div>
  );
}
