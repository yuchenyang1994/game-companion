import { FormEvent, useEffect, useRef, useState } from "react";
import {
  AlertCircle,
  Check,
  CheckCircle2,
  ChevronDown,
  Cloud,
  Cpu,
  Download,
  ExternalLink,
  Gamepad2,
  Globe,
  HardDrive,
  Keyboard,
  Loader2,
  Mic,
  PictureInPicture2,
  RefreshCw,
  Save,
  ShieldCheck,
  Trash2,
  Volume2,
} from "lucide-react";
import {
  useCompanionStore,
  type LocalModelInfo,
} from "@game-companion/shared-client";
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
import {
  GAMEPAD_PRESETS,
  KEYBOARD_PRESETS,
  VLM_PROVIDER_PRESETS,
  inferVlmProviderId,
} from "@/lib/constants";
import { isTauriDesktop } from "@/tauriBridge";

const UNBOUND_SENTINEL = "__none__";

function formatMb(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function VoiceModeSwitcher({
  value,
  onChange,
}: {
  value: string;
  onChange: (next: string) => void;
}) {
  const normalized =
    value === "cloud_openai_compat" || value === "disabled"
      ? value
      : "local_sherpa";
  const options = [
    { id: "local_sherpa", label: "本地模型", icon: HardDrive },
    { id: "cloud_openai_compat", label: "云端 API", icon: Cloud },
    { id: "disabled", label: "关闭", icon: null },
  ] as const;

  return (
    <div className="inline-flex shrink-0 rounded-lg border border-border bg-background p-0.5">
      {options.map((opt) => {
        const active = normalized === opt.id;
        const Icon = opt.icon;
        return (
          <button
            key={opt.id}
            type="button"
            onClick={() => onChange(opt.id)}
            className={`inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium cursor-pointer transition-colors ${
              active
                ? "bg-primary/20 text-indigo-200 shadow-sm"
                : "text-muted-foreground hover:text-foreground"
            }`}
          >
            {Icon && <Icon className="h-3 w-3" />}
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}

function LocalModelCard({
  model,
  onDownload,
  onDelete,
}: {
  model: LocalModelInfo;
  onDownload: (id: string) => void;
  onDelete: (id: string) => void;
}) {
  const busy = model.status === "downloading" || model.status === "extracting";
  const ready = model.status === "ready";
  const failed = model.status === "error";

  return (
    <div className="rounded-lg border border-border bg-background/60 p-3.5 space-y-2.5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 space-y-0.5">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-xs font-medium text-foreground">
              {model.name}
            </span>
            <Badge variant="outline" className="font-mono text-[10px]">
              {model.size_hint}
            </Badge>
            {ready && <Badge variant="success">已就绪</Badge>}
            {model.status === "not_downloaded" && (
              <Badge variant="warning">未下载</Badge>
            )}
            {busy && (
              <Badge variant="info">
                {model.status === "extracting"
                  ? "解压中..."
                  : `下载中 ${Math.round(model.progress)}%`}
              </Badge>
            )}
            {failed && <Badge variant="destructive">下载失败</Badge>}
          </div>
          <p className="text-[11px] text-muted-foreground">
            {model.description}
          </p>
        </div>

        <div className="flex items-center gap-1.5 shrink-0">
          {ready ? (
            <Button
              type="button"
              size="sm"
              variant="ghost"
              className="text-muted-foreground hover:text-destructive"
              onClick={() => onDelete(model.id)}
              title="删除本地模型文件"
            >
              <Trash2 className="h-3.5 w-3.5" />
              删除
            </Button>
          ) : (
            <Button
              type="button"
              size="sm"
              variant={failed ? "outline" : "default"}
              disabled={busy}
              onClick={() => onDownload(model.id)}
            >
              {busy ? (
                <>
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  {model.status === "extracting" ? "解压中" : "下载中"}
                </>
              ) : (
                <>
                  <Download className="h-3.5 w-3.5" />
                  {failed ? "重试下载" : "下载模型"}
                </>
              )}
            </Button>
          )}
        </div>
      </div>

      {busy && (
        <div className="space-y-1">
          <div className="h-1.5 w-full overflow-hidden rounded-full bg-secondary">
            <div
              className="h-full rounded-full bg-primary transition-all duration-300"
              style={{ width: `${Math.max(4, Math.min(100, model.progress))}%` }}
            />
          </div>
          <div className="flex items-center justify-between text-[11px] text-muted-foreground">
            <span>{model.stage ?? "正在下载..."}</span>
            <span className="font-mono">
              {model.total_bytes
                ? `${formatMb(model.downloaded_bytes)} / ${formatMb(model.total_bytes)}`
                : `${Math.round(model.progress)}%`}
            </span>
          </div>
        </div>
      )}

      {failed && model.error && (
        <div className="flex items-start gap-1.5 rounded-md border border-destructive/30 bg-destructive/10 px-2.5 py-1.5 text-[11px] text-red-300">
          <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span className="break-all">{model.error}</span>
        </div>
      )}

      {!model.local_runtime_enabled && (
        <p className="text-[11px] text-amber-300/90">
          提示：当前二进制未编译 local-sherpa 特性，请使用{" "}
          <span className="font-mono">--features local-sherpa</span> 启动或切换至云端 API。
        </p>
      )}
    </div>
  );
}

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
    models,
    capturingHotkeyTarget,
    connect,
    setVadEnabled,
    updatePttConfig,
    startHotkeyCapture,
    bindWaylandShortcut,
    setPrivilegedInputEnabled,
    setAudioInputDevice,
    refreshAudioInputDevices,
    saveProviders,
    fetchModels,
    downloadModel,
    deleteModel,
    fetchVlmModels,
  } = useCompanionStore();

  const [tab, setTab] = useState(initialTab);
  useEffect(() => {
    setTab(initialTab);
  }, [initialTab]);

  // Providers 表单状态
  const [vlmProvider, setVlmProvider] = useState("gemini");
  const [vlmAdapter, setVlmAdapter] = useState<string | null>("gemini");
  const [vlmModel, setVlmModel] = useState("");
  const [vlmBaseUrl, setVlmBaseUrl] = useState("");
  const [vlmApiKey, setVlmApiKey] = useState("");
  const [vlmReasoningEffort, setVlmReasoningEffort] = useState<string>(UNBOUND_SENTINEL);
  const [remoteVlmModels, setRemoteVlmModels] = useState<string[]>([]);
  const [loadingVlmModels, setLoadingVlmModels] = useState(false);
  const [vlmModelsError, setVlmModelsError] = useState<string | null>(null);
  const [modelDropdownOpen, setModelDropdownOpen] = useState(false);
  const modelComboRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!modelDropdownOpen) return;
    const onPointerDown = (e: MouseEvent) => {
      if (
        modelComboRef.current &&
        !modelComboRef.current.contains(e.target as Node)
      ) {
        setModelDropdownOpen(false);
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    return () => document.removeEventListener("mousedown", onPointerDown);
  }, [modelDropdownOpen]);

  const [searchKind, setSearchKind] = useState("disabled");
  const [searchBaseUrl, setSearchBaseUrl] = useState("");
  const [searchApiKey, setSearchApiKey] = useState("");

  const [sttKind, setSttKind] = useState("local_sherpa");
  const [sttCloudModel, setSttCloudModel] = useState("");
  const [sttEndpoint, setSttEndpoint] = useState("");
  const [sttApiKey, setSttApiKey] = useState("");

  const [ttsKind, setTtsKind] = useState("local_sherpa");
  const [ttsCloudModel, setTtsCloudModel] = useState("");
  const [ttsEndpoint, setTtsEndpoint] = useState("");
  const [ttsVoice, setTtsVoice] = useState("");
  const [ttsSpeed, setTtsSpeed] = useState(1.25);
  const [ttsApiKey, setTtsApiKey] = useState("");

  const [originInput, setOriginInput] = useState(serverOrigin);
  const [saving, setSaving] = useState(false);
  const [saveNotice, setSaveNotice] = useState<string | null>(null);

  useEffect(() => {
    if (!config) return;
    const inferredProvider = inferVlmProviderId(config.providers.vlm);
    const matchedPreset = VLM_PROVIDER_PRESETS.find((p) => p.id === inferredProvider);
    setVlmProvider(inferredProvider);
    setVlmAdapter(config.providers.vlm.adapter ?? matchedPreset?.adapter ?? null);
    setVlmModel(config.providers.vlm.model);
    setVlmBaseUrl(config.providers.vlm.base_url ?? "");
    setVlmReasoningEffort(config.providers.vlm.reasoning_effort || UNBOUND_SENTINEL);
    setSearchKind(config.providers.search.kind || "disabled");
    setSearchBaseUrl(config.providers.search.base_url ?? "");
    setSttKind(config.providers.stt.kind || "local_sherpa");
    setSttCloudModel(config.providers.stt.cloud_model ?? "");
    setSttEndpoint(config.providers.stt.endpoint ?? "");
    setTtsKind(config.providers.tts.kind || "local_sherpa");
    setTtsCloudModel(config.providers.tts.cloud_model ?? "");
    setTtsEndpoint(config.providers.tts.endpoint ?? "");
    setTtsVoice(config.providers.tts.voice ?? "");
    setTtsSpeed(config.providers.tts.speed ?? 1.25);
  }, [config]);

  useEffect(() => {
    if (connected && tab === "voice") {
      fetchModels();
      refreshAudioInputDevices();
    }
  }, [connected, tab, fetchModels, refreshAudioInputDevices]);

  const anyModelBusy = models.some(
    (m) => m.status === "downloading" || m.status === "extracting"
  );
  useEffect(() => {
    if (!connected || !anyModelBusy) return;
    const timer = setInterval(() => {
      fetchModels();
    }, 800);
    return () => clearInterval(timer);
  }, [connected, anyModelBusy, fetchModels]);

  const handleSaveProviders = async (clearStoredKeys = false) => {
    if (!config) return;
    setSaving(true);
    try {
      const p = config.providers;
      await saveProviders({
        stt: {
          kind: sttKind,
          model_dir: null,
          cloud_model: sttCloudModel.trim() ? sttCloudModel.trim() : null,
          endpoint: sttEndpoint.trim() ? sttEndpoint.trim() : null,
          api_key_env: p.stt.api_key_env,
          api_key: clearStoredKeys ? "" : sttApiKey.trim() ? sttApiKey.trim() : undefined,
          num_threads: p.stt.num_threads,
        },
        tts: {
          kind: ttsKind,
          model_dir: null,
          cloud_model: ttsCloudModel.trim() ? ttsCloudModel.trim() : null,
          voice: ttsVoice.trim() ? ttsVoice.trim() : null,
          speed: ttsSpeed,
          endpoint: ttsEndpoint.trim() ? ttsEndpoint.trim() : null,
          api_key_env: p.tts.api_key_env,
          api_key: clearStoredKeys ? "" : ttsApiKey.trim() ? ttsApiKey.trim() : undefined,
          num_threads: p.tts.num_threads,
        },
        vlm: {
          provider: vlmProvider,
          model: vlmModel.trim() || p.vlm.model,
          adapter: vlmAdapter,
          base_url: vlmBaseUrl.trim() ? vlmBaseUrl.trim() : null,
          api_key_env: p.vlm.api_key_env,
          api_key: clearStoredKeys ? "" : vlmApiKey.trim() ? vlmApiKey.trim() : undefined,
          reasoning_effort:
            vlmReasoningEffort === UNBOUND_SENTINEL ? null : vlmReasoningEffort,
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

  const activeVlmPreset =
    VLM_PROVIDER_PRESETS.find((p) => p.id === vlmProvider) ??
    VLM_PROVIDER_PRESETS[0];

  const handleSelectVlmProvider = (nextId: string) => {
    const preset = VLM_PROVIDER_PRESETS.find((p) => p.id === nextId);
    if (!preset) return;
    setVlmProvider(preset.id);
    setVlmAdapter(preset.adapter);
    setVlmBaseUrl(preset.defaultBaseUrl);
    setRemoteVlmModels([]);
    setVlmModelsError(null);
    if (preset.defaultModel) {
      setVlmModel(preset.defaultModel);
    }
  };

  const handleFetchRemoteVlmModels = async () => {
    setLoadingVlmModels(true);
    setVlmModelsError(null);
    try {
      const list = await fetchVlmModels({
        adapter: vlmAdapter,
        base_url: vlmBaseUrl.trim() ? vlmBaseUrl.trim() : null,
        api_key: vlmApiKey.trim() ? vlmApiKey.trim() : null,
      });
      setRemoteVlmModels(list);
      setModelDropdownOpen(true);
      if (list.length === 0) {
        setVlmModelsError("该接口返回了空的模型列表，你可以直接手动输入模型名。");
      }
    } catch (err) {
      setVlmModelsError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoadingVlmModels(false);
    }
  };

  const modelChoices =
    remoteVlmModels.length > 0
      ? remoteVlmModels
      : activeVlmPreset.suggestedModels;
  const trimmedModelQuery = vlmModel.trim().toLowerCase();
  const filteredModelChoices =
    trimmedModelQuery && !modelChoices.some((m) => m.toLowerCase() === trimmedModelQuery)
      ? modelChoices.filter((m) => m.toLowerCase().includes(trimmedModelQuery))
      : modelChoices;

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
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <CardTitle>多模态视觉大模型（VLM）</CardTitle>
                    <CardDescription className="mt-1">
                      选择常用供应商自动填充协议与端点，亦可随时自定义模型名或中转 Base URL。
                    </CardDescription>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <Badge variant="outline">{activeVlmPreset.protocolLabel}</Badge>
                    <Badge
                      variant={
                        !activeVlmPreset.requiresApiKey ||
                        config?.providers.vlm.api_key_status.has_key
                          ? "success"
                          : "warning"
                      }
                    >
                      {!activeVlmPreset.requiresApiKey
                        ? "本地免 Key"
                        : config?.providers.vlm.api_key_status.has_key
                        ? `${config.providers.vlm.api_key_status.masked} (${config.providers.vlm.api_key_status.source})`
                        : "未配置 Key (Mock)"}
                    </Badge>
                  </div>
                </div>
              </CardHeader>
              <CardContent className="space-y-4">
                <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
                  <div className="space-y-1.5">
                    <label className="text-xs font-medium text-foreground">
                      模型供应商（Provider）
                    </label>
                    <Select
                      value={vlmProvider}
                      onValueChange={handleSelectVlmProvider}
                    >
                      <SelectTrigger>
                        <SelectValue placeholder="选择供应商" />
                      </SelectTrigger>
                      <SelectContent>
                        {VLM_PROVIDER_PRESETS.map((preset) => (
                          <SelectItem key={preset.id} value={preset.id}>
                            {preset.label}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </div>

                  <div className="space-y-1.5" ref={modelComboRef}>
                    <div className="flex items-center justify-between gap-2">
                      <label className="text-xs font-medium text-foreground">
                        模型名称（可下拉选择或输入）
                      </label>
                      <button
                        type="button"
                        disabled={!connected || loadingVlmModels}
                        onClick={handleFetchRemoteVlmModels}
                        className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] font-medium text-indigo-300 hover:bg-primary/15 hover:text-indigo-200 disabled:opacity-50 cursor-pointer transition-colors"
                        title="从当前供应商的 /models 接口实时拉取可用模型列表"
                      >
                        <RefreshCw
                          className={`h-3 w-3 ${loadingVlmModels ? "animate-spin" : ""}`}
                        />
                        {loadingVlmModels
                          ? "拉取中..."
                          : remoteVlmModels.length > 0
                          ? `刷新 (${remoteVlmModels.length})`
                          : "拉取在线模型"}
                      </button>
                    </div>
                    <div className="relative">
                      <Input
                        value={vlmModel}
                        onFocus={() => setModelDropdownOpen(true)}
                        onChange={(e) => {
                          setVlmModel(e.target.value);
                          setModelDropdownOpen(true);
                        }}
                        placeholder={
                          activeVlmPreset.defaultModel || "输入或点选模型 ID"
                        }
                        className="pr-8 font-mono"
                      />
                      <button
                        type="button"
                        tabIndex={-1}
                        onClick={() => setModelDropdownOpen((open) => !open)}
                        className="absolute inset-y-0 right-0 flex items-center px-2.5 text-muted-foreground hover:text-foreground cursor-pointer"
                        aria-label="展开模型列表"
                      >
                        <ChevronDown
                          className={`h-4 w-4 transition-transform ${
                            modelDropdownOpen ? "rotate-180" : ""
                          }`}
                        />
                      </button>

                      {modelDropdownOpen && (
                        <div className="absolute left-0 right-0 top-[calc(100%+4px)] z-50 max-h-64 overflow-y-auto rounded-lg border border-border bg-popover p-1 text-popover-foreground shadow-xl">
                          <div className="flex items-center justify-between px-2 py-1 text-[10px] text-muted-foreground">
                            <span>
                              {remoteVlmModels.length > 0
                                ? `在线拉取的模型 (${filteredModelChoices.length}/${remoteVlmModels.length})`
                                : "预设推荐模型（可点右上角拉取在线列表）"}
                            </span>
                            {remoteVlmModels.length > 0 && (
                              <span className="text-emerald-400">Live</span>
                            )}
                          </div>
                          {filteredModelChoices.length === 0 ? (
                            <div className="px-2 py-2 text-xs text-muted-foreground">
                              无匹配预设，可直接按当前输入保存自定义模型名
                            </div>
                          ) : (
                            filteredModelChoices.map((modelId) => {
                              const selected = vlmModel.trim() === modelId;
                              return (
                                <button
                                  key={modelId}
                                  type="button"
                                  onClick={() => {
                                    setVlmModel(modelId);
                                    setModelDropdownOpen(false);
                                  }}
                                  className={`flex w-full items-center justify-between gap-2 rounded-md px-2 py-1.5 text-left font-mono text-xs cursor-pointer transition-colors ${
                                    selected
                                      ? "bg-primary/20 text-indigo-200"
                                      : "text-foreground hover:bg-accent"
                                  }`}
                                >
                                  <span className="truncate">{modelId}</span>
                                  {selected && (
                                    <Check className="h-3.5 w-3.5 shrink-0 text-primary" />
                                  )}
                                </button>
                              );
                            })
                          )}
                        </div>
                      )}
                    </div>
                    {vlmModelsError && (
                      <p className="text-[11px] text-amber-300/90 break-all">
                        {vlmModelsError}
                      </p>
                    )}
                  </div>
                </div>

                {activeVlmPreset.suggestedModels.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="text-[11px] text-muted-foreground">推荐模型：</span>
                    {activeVlmPreset.suggestedModels.map((modelId) => {
                      const selected = vlmModel.trim() === modelId;
                      return (
                        <button
                          key={modelId}
                          type="button"
                          onClick={() => setVlmModel(modelId)}
                          className={`rounded-md border px-2 py-0.5 font-mono text-[11px] cursor-pointer transition-colors ${
                            selected
                              ? "border-primary/60 bg-primary/20 text-indigo-200"
                              : "border-border bg-background/60 text-muted-foreground hover:border-border/80 hover:text-foreground"
                          }`}
                        >
                          {modelId}
                        </button>
                      );
                    })}
                  </div>
                )}

                <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
                  <div className="space-y-1.5">
                    <label className="text-xs font-medium text-foreground">
                      Base URL（可按国内 / 海外 / 代理微调）
                    </label>
                    <Input
                      value={vlmBaseUrl}
                      onChange={(e) => setVlmBaseUrl(e.target.value)}
                      placeholder={activeVlmPreset.baseUrlPlaceholder}
                    />
                  </div>
                  <div className="space-y-1.5">
                    <label className="text-xs font-medium text-foreground">
                      {activeVlmPreset.requiresApiKey
                        ? "API Key（不修改请留空）"
                        : "API Key（本地模型无需填写）"}
                    </label>
                    <Input
                      type="password"
                      disabled={!activeVlmPreset.requiresApiKey}
                      value={vlmApiKey}
                      onChange={(e) => setVlmApiKey(e.target.value)}
                      placeholder={
                        activeVlmPreset.requiresApiKey
                          ? "输入新 Key（留空保持当前）"
                          : "Ollama 本地运行无需 API Key"
                      }
                    />
                  </div>
                  <div className="space-y-1.5">
                    <label className="text-xs font-medium text-foreground">
                      思考深度（Reasoning Effort）
                    </label>
                    <Select
                      value={vlmReasoningEffort}
                      onValueChange={setVlmReasoningEffort}
                    >
                      <SelectTrigger>
                        <SelectValue placeholder="模型默认" />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value={UNBOUND_SENTINEL}>模型默认（不传参）</SelectItem>
                        <SelectItem value="none">关闭思考 (none · 最快最省)</SelectItem>
                        <SelectItem value="minimal">极低思考 (minimal)</SelectItem>
                        <SelectItem value="low">低思考 (low · 陪玩推荐)</SelectItem>
                        <SelectItem value="medium">中等思考 (medium)</SelectItem>
                        <SelectItem value="high">深度思考 (high)</SelectItem>
                      </SelectContent>
                    </Select>
                  </div>
                </div>

                <p className="text-[11px] text-muted-foreground">
                  {activeVlmPreset.hint} 思考模型（如 Qwen3 / Gemini / GLM）推荐设为「关闭思考」或「低思考」以提速省额度；老模型若报错请保持「模型默认」。
                </p>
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
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div>
                    <CardTitle className="flex items-center gap-1.5">
                      <Mic className="h-4 w-4 text-primary" />
                      麦克风与收音
                    </CardTitle>
                    <CardDescription className="mt-1">
                      直接指定物理耳麦可绕过 EasyEffects 等虚拟混音回环，切换后立即热生效。
                    </CardDescription>
                  </div>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={!state?.agent_connected}
                    onClick={() => refreshAudioInputDevices()}
                  >
                    <RefreshCw className="h-3.5 w-3.5" />
                    刷新设备
                  </Button>
                </div>
              </CardHeader>
              <CardContent className="space-y-4">
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-foreground">
                    麦克风输入设备
                  </label>
                  <Select
                    value={state?.selected_audio_input || UNBOUND_SENTINEL}
                    disabled={!state?.agent_connected}
                    onValueChange={(val) =>
                      setAudioInputDevice(val === UNBOUND_SENTINEL ? null : val)
                    }
                  >
                    <SelectTrigger>
                      <SelectValue placeholder="跟随系统默认" />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value={UNBOUND_SENTINEL}>跟随系统默认</SelectItem>
                      {(state?.audio_input_devices ?? []).map((dev) => (
                        <SelectItem key={dev.id} value={dev.id}>
                          {dev.label}
                          {dev.is_default ? "（系统默认）" : ""}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                  <p className="text-[11px] text-muted-foreground">
                    {(state?.audio_input_devices?.length ?? 0) > 0
                      ? `已发现 ${state?.audio_input_devices?.length} 个输入设备；若使用 EasyEffects 出现回音，请直接选择物理耳麦设备。`
                      : "连接本机 Agent 后自动列出可用麦克风设备。"}
                  </p>
                </div>

                <Separator />

                <div className="flex items-center justify-between gap-4">
                  <div className="space-y-0.5">
                    <div className="text-xs font-medium text-foreground">
                      常开麦自动人声检测（VAD）
                    </div>
                    <p className="text-[11px] text-muted-foreground">
                      戴耳麦时开启后无需按键、开口即聊且可随时打断 AI 播报；外放建议关闭并使用快捷键说话。
                    </p>
                  </div>
                  <Switch
                    checked={state?.vad_enabled ?? false}
                    disabled={!state?.agent_connected}
                    onCheckedChange={(checked) => setVadEnabled(checked)}
                  />
                </div>
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div>
                    <CardTitle>语音识别（STT）</CardTitle>
                    <CardDescription className="mt-1">
                      {sttKind === "cloud_openai_compat"
                        ? "使用云端 OpenAI 兼容语音转文字接口（如硅基流动 SenseVoice / Groq Whisper）。"
                        : sttKind === "disabled"
                        ? "已关闭语音识别，仅使用文字聊天。"
                        : "本地离线语音识别（SenseVoice），零云端费用且带情绪标签，模型自动托管无需配置路径。"}
                    </CardDescription>
                  </div>
                  <VoiceModeSwitcher value={sttKind} onChange={setSttKind} />
                </div>
              </CardHeader>
              <CardContent>
                {sttKind === "cloud_openai_compat" ? (
                  <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
                    <div className="space-y-1.5">
                      <label className="text-xs font-medium text-foreground">云端模型名</label>
                      <Input
                        value={sttCloudModel}
                        onChange={(e) => setSttCloudModel(e.target.value)}
                        placeholder="如 FunAudioLLM/SenseVoiceSmall"
                      />
                    </div>
                    <div className="space-y-1.5">
                      <label className="text-xs font-medium text-foreground">云端 Base URL</label>
                      <Input
                        value={sttEndpoint}
                        onChange={(e) => setSttEndpoint(e.target.value)}
                        placeholder="如 https://api.siliconflow.cn/v1"
                      />
                    </div>
                    <div className="space-y-1.5">
                      <label className="text-xs font-medium text-foreground">
                        API Key（不改留空）
                      </label>
                      <Input
                        type="password"
                        value={sttApiKey}
                        onChange={(e) => setSttApiKey(e.target.value)}
                        placeholder={`当前来源: ${config?.providers.stt.api_key_status.source ?? "none"}`}
                      />
                    </div>
                  </div>
                ) : sttKind === "disabled" ? (
                  <p className="text-xs text-muted-foreground">
                    语音识别已关闭。如需随时连麦说话，请切换至「本地模型」或「云端 API」并点击保存。
                  </p>
                ) : (
                  <div className="space-y-2.5">
                    {models
                      .filter((m) => m.kind === "stt")
                      .map((model) => (
                        <LocalModelCard
                          key={model.id}
                          model={model}
                          onDownload={(id) => downloadModel(id)}
                          onDelete={(id) => deleteModel(id)}
                        />
                      ))}
                    {models.filter((m) => m.kind === "stt").length === 0 && (
                      <p className="text-xs text-muted-foreground">
                        {connected ? "正在加载本地模型状态..." : "连接服务端后即可管理并一键下载本地模型。"}
                      </p>
                    )}
                  </div>
                )}
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div>
                    <CardTitle>语音合成（TTS）</CardTitle>
                    <CardDescription className="mt-1">
                      {ttsKind === "cloud_openai_compat"
                        ? "使用云端 OpenAI 兼容语音合成接口（/v1/audio/speech）。"
                        : ttsKind === "disabled"
                        ? "已关闭语音播报，仅展示文字与悬浮窗字幕。"
                        : "本地离线流式语音合成（Matcha-TTS），支持 <10ms 打断，模型自动托管无需配置路径。"}
                    </CardDescription>
                  </div>
                  <VoiceModeSwitcher value={ttsKind} onChange={setTtsKind} />
                </div>
              </CardHeader>
              <CardContent>
                {ttsKind === "cloud_openai_compat" ? (
                  <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
                    <div className="space-y-1.5">
                      <label className="text-xs font-medium text-foreground">云端模型名</label>
                      <Input
                        value={ttsCloudModel}
                        onChange={(e) => setTtsCloudModel(e.target.value)}
                        placeholder="如 tts-1 / FunAudioLLM/CosyVoice2-0.5B"
                      />
                    </div>
                    <div className="space-y-1.5">
                      <label className="text-xs font-medium text-foreground">音色（Voice）</label>
                      <Input
                        value={ttsVoice}
                        onChange={(e) => setTtsVoice(e.target.value)}
                        placeholder="如 alloy / alex"
                      />
                    </div>
                    <div className="space-y-1.5">
                      <label className="text-xs font-medium text-foreground">云端 Base URL</label>
                      <Input
                        value={ttsEndpoint}
                        onChange={(e) => setTtsEndpoint(e.target.value)}
                        placeholder="如 https://api.openai.com/v1"
                      />
                    </div>
                    <div className="space-y-1.5">
                      <label className="text-xs font-medium text-foreground">
                        API Key（不改留空）
                      </label>
                      <Input
                        type="password"
                        value={ttsApiKey}
                        onChange={(e) => setTtsApiKey(e.target.value)}
                        placeholder={`当前来源: ${config?.providers.tts.api_key_status.source ?? "none"}`}
                      />
                    </div>
                  </div>
                ) : ttsKind === "disabled" ? (
                  <p className="text-xs text-muted-foreground">
                    语音播报已关闭，AI 回复将仅以文字和透明悬浮窗字幕形式展示。
                  </p>
                ) : (
                  <div className="space-y-3">
                    {models
                      .filter((m) => m.kind === "tts")
                      .map((model) => (
                        <LocalModelCard
                          key={model.id}
                          model={model}
                          onDownload={(id) => downloadModel(id)}
                          onDelete={(id) => deleteModel(id)}
                        />
                      ))}
                    {models.filter((m) => m.kind === "tts").length === 0 && (
                      <p className="text-xs text-muted-foreground">
                        {connected ? "正在加载本地模型状态..." : "连接服务端后即可管理并一键下载本地模型。"}
                      </p>
                    )}
                    <div className="flex flex-wrap items-center justify-between gap-4 rounded-lg border border-border/70 bg-background/40 px-3.5 py-2.5">
                      <div>
                        <div className="text-xs font-medium text-foreground">
                          播报语速
                        </div>
                        <p className="text-[11px] text-muted-foreground">
                          默认 1.25x 更接近朋友日常聊天节奏，点击「保存并热生效」立即生效。
                        </p>
                      </div>
                      <div className="inline-flex rounded-lg border border-border bg-background p-0.5">
                        {[1.0, 1.15, 1.25, 1.35, 1.5].map((sp) => (
                          <button
                            key={sp}
                            type="button"
                            onClick={() => setTtsSpeed(sp)}
                            className={`rounded-md px-2 py-1 font-mono text-[11px] font-medium cursor-pointer transition-colors ${
                              Math.abs(ttsSpeed - sp) < 0.01
                                ? "bg-primary/20 text-indigo-200"
                                : "text-muted-foreground hover:text-foreground"
                            }`}
                          >
                            {sp}x
                          </button>
                        ))}
                      </div>
                    </div>
                    <div className="flex items-center justify-between gap-4 rounded-lg border border-border/70 bg-background/40 px-3.5 py-2.5">
                      <div>
                        <div className="text-xs font-medium text-foreground">
                          本地音色编号（Speaker ID）
                        </div>
                        <p className="text-[11px] text-muted-foreground">
                          单音色模型留空默认 0；多音色模型可填数字编号。
                        </p>
                      </div>
                      <Input
                        value={ttsVoice}
                        onChange={(e) => setTtsVoice(e.target.value)}
                        placeholder="0"
                        className="w-24 text-center font-mono"
                      />
                    </div>
                  </div>
                )}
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
                      {!state?.vision?.input.privileged_helper_active && (
                        <p className="text-[11px] text-amber-300/80">
                          录制或全局触发鼠标侧键 / 键盘 evdev 需先开启下方「临时键鼠授权」。
                        </p>
                      )}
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
                      <p className="text-[11px] text-muted-foreground">
                        {state?.vision?.input.available
                          ? "已识别输入设备，支持录制按键、十字键与 LT/RT 扳机（6 秒内按下）。"
                          : "未检测到可读手柄设备，插入手柄后 2 秒内自动零权限识别。"}
                      </p>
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
