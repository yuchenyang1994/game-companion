import { FormEvent, useEffect, useState } from "react";
import {
  Chattiness,
  HotkeyBinding,
  LocalPaceState,
  useCompanionStore,
} from "@game-companion/shared-client";
import { invokeTauri, isTauriDesktop, OverlayStatus } from "./tauriBridge";

const KEYBOARD_PRESETS: HotkeyBinding[] = [
  { label: "RightAlt", linux_code: 100 },
  { label: "CapsLock", linux_code: 58 },
  { label: "Grave(`)", linux_code: 41 },
  { label: "V", linux_code: 47 },
  { label: "F8", linux_code: 66 },
  { label: "MouseSide1", linux_code: 0x113 },
  { label: "MouseSide2", linux_code: 0x114 },
];

const GAMEPAD_PRESETS: HotkeyBinding[] = [
  { label: "PadSelect", linux_code: 0x13a },
  { label: "L3", linux_code: 0x13d },
  { label: "R3", linux_code: 0x13e },
  { label: "PadLB", linux_code: 0x136 },
  { label: "BackPaddle1", linux_code: 0x2c0 },
  { label: "BackPaddle2", linux_code: 0x2c1 },
];

const CHATTINESS_OPTIONS: { value: Chattiness; label: string }[] = [
  { value: "quiet", label: "安静军师" },
  { value: "normal", label: "正常朋友" },
  { value: "chatty", label: "话痨损友" },
];

const PACE_LABELS: Record<LocalPaceState, string> = {
  static: "静止",
  active: "探索活动",
  combat_muted: "激战静音",
  cutscene_muted: "播片静音",
  menu_thinking: "菜单/思考",
  afk: "离席挂机",
};

export function App() {
  const {
    serverOrigin,
    connected,
    state,
    config,
    activity,
    capturingHotkeyTarget,
    lastError,
    connect,
    sendCommand,
    setMuted,
    setChattiness,
    setCaptureEnabled,
    setVadEnabled,
    updatePttConfig,
    startHotkeyCapture,
    switchGame,
    createGame,
    saveProviders,
  } = useCompanionStore();

  const [originInput, setOriginInput] = useState(serverOrigin);
  const [draft, setDraft] = useState("");
  const [newGameId, setNewGameId] = useState("");
  const [newGameNotes, setNewGameNotes] = useState("");
  const [showSettings, setShowSettings] = useState(false);

  const [vlmModel, setVlmModel] = useState("");
  const [vlmBaseUrl, setVlmBaseUrl] = useState("");
  const [vlmApiKey, setVlmApiKey] = useState("");
  const [sttKind, setSttKind] = useState("local_sherpa");
  const [sttModelOrDir, setSttModelOrDir] = useState("");
  const [sttEndpoint, setSttEndpoint] = useState("");
  const [sttApiKey, setSttApiKey] = useState("");
  const [ttsKind, setTtsKind] = useState("local_sherpa");
  const [ttsModelOrDir, setTtsModelOrDir] = useState("");
  const [ttsEndpoint, setTtsEndpoint] = useState("");
  const [ttsVoice, setTtsVoice] = useState("");
  const [ttsApiKey, setTtsApiKey] = useState("");
  const [saveNotice, setSaveNotice] = useState<string | null>(null);
  const [overlayVisible, setOverlayVisible] = useState(false);
  const [overlayClickThrough, setOverlayClickThrough] = useState(false);

  useEffect(() => {
    connect(serverOrigin);
    if (isTauriDesktop()) {
      invokeTauri<OverlayStatus>("get_overlay_status")
        .then((res) => {
          if (res) {
            setOverlayVisible(res.visible);
            setOverlayClickThrough(res.click_through);
          }
        })
        .catch(() => {});
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const handleToggleOverlay = async () => {
    if (!isTauriDesktop()) {
      window.open(`${window.location.origin}/?view=overlay`, "_blank", "width=480,height=190");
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

  useEffect(() => {
    if (config) {
      setVlmModel(config.providers.vlm.model);
      setVlmBaseUrl(config.providers.vlm.base_url ?? "");
      setSttKind(config.providers.stt.kind);
      setSttModelOrDir(config.providers.stt.model_dir ?? "");
      setSttEndpoint(config.providers.stt.endpoint ?? "");
      setTtsKind(config.providers.tts.kind);
      setTtsModelOrDir(config.providers.tts.model_dir ?? "");
      setTtsEndpoint(config.providers.tts.endpoint ?? "");
      setTtsVoice(config.providers.tts.voice ?? "");
    }
  }, [config]);

  const handleReconnect = (e: FormEvent) => {
    e.preventDefault();
    connect(originInput.trim());
  };

  const handleSend = (e: FormEvent) => {
    e.preventDefault();
    if (!draft.trim()) return;
    sendCommand({ type: "send_text_message", text: draft.trim() });
    setDraft("");
  };

  const handleCreateGame = async (e: FormEvent) => {
    e.preventDefault();
    const id = newGameId.trim();
    if (!id) return;
    await createGame(id, newGameNotes.trim());
    setNewGameId("");
    setNewGameNotes("");
  };

  const handleSaveVlm = async (e: FormEvent, clearStoredKey = false) => {
    e.preventDefault();
    if (!config) return;
    const p = config.providers;
    await saveProviders({
      stt: {
        kind: sttKind,
        model_dir: sttModelOrDir.trim() ? sttModelOrDir.trim() : null,
        endpoint: sttEndpoint.trim() ? sttEndpoint.trim() : null,
        api_key_env: p.stt.api_key_env,
        api_key: sttApiKey.trim() ? sttApiKey.trim() : undefined,
        num_threads: p.stt.num_threads,
      },
      tts: {
        kind: ttsKind,
        model_dir: ttsModelOrDir.trim() ? ttsModelOrDir.trim() : null,
        voice: ttsVoice.trim() ? ttsVoice.trim() : null,
        endpoint: ttsEndpoint.trim() ? ttsEndpoint.trim() : null,
        api_key_env: p.tts.api_key_env,
        api_key: ttsApiKey.trim() ? ttsApiKey.trim() : undefined,
        num_threads: p.tts.num_threads,
      },
      vlm: {
        model: vlmModel.trim() || p.vlm.model,
        adapter: p.vlm.adapter,
        base_url: vlmBaseUrl.trim() ? vlmBaseUrl.trim() : null,
        api_key_env: p.vlm.api_key_env,
        api_key: clearStoredKey ? "" : vlmApiKey.trim() ? vlmApiKey.trim() : undefined,
        compaction_model: p.vlm.compaction_model,
        keep_recent_image_turns: p.vlm.keep_recent_image_turns,
        max_messages_before_compact: p.vlm.max_messages_before_compact,
        max_l1_summaries_before_rollup: p.vlm.max_l1_summaries_before_rollup,
      },
      search: {
        kind: p.search.kind,
        base_url: p.search.base_url,
        api_key_env: p.search.api_key_env,
      },
    });
    setVlmApiKey("");
    setSttApiKey("");
    setTtsApiKey("");
    setSaveNotice(clearStoredKey ? "已清除本地 Key（回退环境变量）" : "已保存到 SQLite 并热生效");
    setTimeout(() => setSaveNotice(null), 2500);
  };

  const activeGameLabel =
    state?.active_game.display_name || state?.active_game.id || "default";

  return (
    <div className="min-h-screen bg-zinc-950 text-zinc-100 p-6 max-w-5xl mx-auto flex flex-col gap-5">
      <header className="flex flex-wrap items-center justify-between gap-4 border-b border-zinc-800 pb-4">
        <div>
          <h1 className="text-xl font-semibold tracking-tight">Game Companion</h1>
          <p className="text-xs text-zinc-400">
            Linux / Steam Deck AI 陪玩控制台 · SQLite 持久化 · 日志式逐层压缩记忆
          </p>
        </div>

        <form onSubmit={handleReconnect} className="flex items-center gap-2">
          <span
            className={`inline-block w-2.5 h-2.5 rounded-full ${
              connected ? "bg-emerald-400" : "bg-rose-500"
            }`}
          />
          <input
            value={originInput}
            onChange={(e) => setOriginInput(e.target.value)}
            className="bg-zinc-900 border border-zinc-700 rounded px-2.5 py-1 text-xs w-52 focus:outline-none focus:border-indigo-400"
            placeholder="http://127.0.0.1:38420"
          />
          <button
            type="submit"
            className="bg-zinc-800 hover:bg-zinc-700 text-xs px-3 py-1 rounded border border-zinc-700"
          >
            连接
          </button>
          <button
            type="button"
            onClick={handleToggleOverlay}
            className={`text-xs px-3 py-1 rounded border ${
              overlayVisible
                ? "bg-emerald-500/20 border-emerald-500/50 text-emerald-200"
                : "bg-zinc-800 hover:bg-zinc-700 border-zinc-700"
            }`}
          >
            {overlayVisible ? "隐藏 Overlay" : "浮窗 Overlay"}
          </button>
          {isTauriDesktop() && overlayVisible && (
            <button
              type="button"
              onClick={handleToggleOverlayClickThrough}
              className={`text-xs px-2.5 py-1 rounded border ${
                overlayClickThrough
                  ? "bg-amber-500/20 border-amber-500/50 text-amber-200"
                  : "bg-zinc-800 hover:bg-zinc-700 border-zinc-700"
              }`}
            >
              {overlayClickThrough ? "解锁穿透" : "点击穿透"}
            </button>
          )}
          <button
            type="button"
            onClick={() => setShowSettings((v) => !v)}
            className="bg-zinc-800 hover:bg-zinc-700 text-xs px-3 py-1 rounded border border-zinc-700"
          >
            {showSettings ? "收起设置" : "模型/Key 设置"}
          </button>
        </form>
      </header>

      {lastError && (
        <div className="bg-rose-950/60 border border-rose-800 text-rose-200 text-xs px-3 py-2 rounded">
          {lastError}
        </div>
      )}

      {showSettings && config && (
        <form
          onSubmit={(e) => handleSaveVlm(e, false)}
          className="bg-zinc-900/90 border border-zinc-700 rounded-lg p-4 space-y-3 text-xs"
        >
          <div className="flex items-center justify-between">
            <span className="font-medium text-zinc-200">
              VLM 模型与 API Key（保存至本地 SQLite 0600，留空 Key 自动回退环境变量）
            </span>
            <span className="text-zinc-400">
              当前 Key 状态：
              {config.providers.vlm.api_key_status.has_key
                ? `${config.providers.vlm.api_key_status.masked} (${config.providers.vlm.api_key_status.source})`
                : "未配置（使用 Mock 模式）"}
            </span>
          </div>
          <div className="grid grid-cols-1 md:grid-cols-3 gap-2">
            <input
              value={vlmModel}
              onChange={(e) => setVlmModel(e.target.value)}
              placeholder="模型名，如 gemini-2.5-flash / deepseek::deepseek-chat / ollama::qwen2.5vl:7b"
              className="bg-zinc-950 border border-zinc-700 rounded px-2.5 py-1.5"
            />
            <input
              value={vlmBaseUrl}
              onChange={(e) => setVlmBaseUrl(e.target.value)}
              placeholder="可选自定义 Base URL（如 OpenRouter / 中转站）"
              className="bg-zinc-950 border border-zinc-700 rounded px-2.5 py-1.5"
            />
            <input
              type="password"
              value={vlmApiKey}
              onChange={(e) => setVlmApiKey(e.target.value)}
              placeholder="输入新 VLM API Key（不改请留空）"
              className="bg-zinc-950 border border-zinc-700 rounded px-2.5 py-1.5"
            />
          </div>

          <div className="pt-2 border-t border-zinc-800 space-y-2">
            <div className="text-zinc-400">
              语音识别 STT（本地优先 `local_sherpa` SenseVoice / 随时可切 `cloud_openai_compat`）
            </div>
            <div className="grid grid-cols-1 md:grid-cols-4 gap-2">
              <select
                value={sttKind}
                onChange={(e) => setSttKind(e.target.value)}
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5"
              >
                <option value="local_sherpa">本地 sherpa-onnx (SenseVoice)</option>
                <option value="cloud_openai_compat">云端 OpenAI 兼容 ASR</option>
                <option value="disabled">关闭 STT</option>
              </select>
              <input
                value={sttModelOrDir}
                onChange={(e) => setSttModelOrDir(e.target.value)}
                placeholder="本地模型目录 或 云端模型名"
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5"
              />
              <input
                value={sttEndpoint}
                onChange={(e) => setSttEndpoint(e.target.value)}
                placeholder="云端 Base URL（本地留空）"
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5"
              />
              <input
                type="password"
                value={sttApiKey}
                onChange={(e) => setSttApiKey(e.target.value)}
                placeholder={`STT Key (${config.providers.stt.api_key_status.source})`}
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5"
              />
            </div>

            <div className="text-zinc-400 pt-1">
              语音合成 TTS（本地优先 `local_sherpa` Matcha/Kokoro/VITS / 随时可切 `cloud_openai_compat`）
            </div>
            <div className="grid grid-cols-1 md:grid-cols-5 gap-2">
              <select
                value={ttsKind}
                onChange={(e) => setTtsKind(e.target.value)}
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5"
              >
                <option value="local_sherpa">本地 sherpa-onnx (Matcha/Kokoro)</option>
                <option value="cloud_openai_compat">云端 OpenAI 兼容 TTS</option>
                <option value="disabled">关闭 TTS</option>
              </select>
              <input
                value={ttsModelOrDir}
                onChange={(e) => setTtsModelOrDir(e.target.value)}
                placeholder="本地模型目录 或 云端模型名"
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5"
              />
              <input
                value={ttsEndpoint}
                onChange={(e) => setTtsEndpoint(e.target.value)}
                placeholder="云端 Base URL（本地留空）"
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5"
              />
              <input
                value={ttsVoice}
                onChange={(e) => setTtsVoice(e.target.value)}
                placeholder="音色 / Speaker ID (如 0)"
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5"
              />
              <input
                type="password"
                value={ttsApiKey}
                onChange={(e) => setTtsApiKey(e.target.value)}
                placeholder={`TTS Key (${config.providers.tts.api_key_status.source})`}
                className="bg-zinc-950 border border-zinc-700 rounded px-2 py-1.5"
              />
            </div>
          </div>
          <div className="flex items-center gap-2">
            <button
              type="submit"
              className="bg-indigo-600 hover:bg-indigo-500 text-white px-3 py-1.5 rounded"
            >
              保存并热生效
            </button>
            <button
              type="button"
              onClick={(e) => handleSaveVlm(e, true)}
              className="bg-zinc-800 hover:bg-zinc-700 border border-zinc-700 px-3 py-1.5 rounded"
            >
              清除本地 Key（回退环境变量）
            </button>
            {saveNotice && <span className="text-emerald-400">{saveNotice}</span>}
          </div>
        </form>
      )}

      <section className="grid grid-cols-1 md:grid-cols-3 gap-4">
        <div className="bg-zinc-900/70 border border-zinc-800 rounded-lg p-4 space-y-2.5">
          <div className="flex items-center justify-between">
            <span className="text-xs text-zinc-400">当前游戏（ID 持久化）</span>
            <span className="text-[11px] text-indigo-300">{state?.fsm_state ?? "offline"}</span>
          </div>
          <div className="text-sm font-medium truncate" title={activeGameLabel}>
            {activeGameLabel}
            {state?.active_game.display_name && (
              <span className="text-xs text-zinc-500 ml-1.5">({state.active_game.id})</span>
            )}
          </div>
          <select
            value={state?.active_game.id ?? "default"}
            onChange={(e) => switchGame(e.target.value)}
            className="w-full bg-zinc-950 border border-zinc-700 rounded px-2 py-1 text-xs"
          >
            {(state?.games ?? []).map((g) => (
              <option key={g.id} value={g.id}>
                {g.display_name ? `${g.display_name} (${g.id})` : g.id}
              </option>
            ))}
          </select>
          <form onSubmit={handleCreateGame} className="flex gap-1.5">
            <input
              value={newGameId}
              onChange={(e) => setNewGameId(e.target.value)}
              placeholder="新建游戏 ID（如 zelda-totk）"
              className="flex-1 bg-zinc-950 border border-zinc-800 rounded px-2 py-1 text-xs"
            />
            <button
              type="submit"
              className="bg-zinc-800 hover:bg-zinc-700 text-xs px-2.5 py-1 rounded border border-zinc-700"
            >
              新建
            </button>
          </form>
          <input
            value={newGameNotes}
            onChange={(e) => setNewGameNotes(e.target.value)}
            placeholder="可选备注（流派/防剧透，新建时一并保存）"
            className="w-full bg-zinc-950 border border-zinc-800 rounded px-2 py-1 text-[11px] text-zinc-300"
          />
        </div>

        <div className="bg-zinc-900/70 border border-zinc-800 rounded-lg p-4 space-y-3">
          <div className="text-xs text-zinc-400">主动搭话与打断控制</div>
          <div className="flex flex-wrap gap-2">
            <button
              onClick={() => setMuted(!(state?.muted ?? false))}
              className={`text-xs px-3 py-1.5 rounded border ${
                state?.muted
                  ? "bg-amber-500/20 border-amber-500/50 text-amber-200"
                  : "bg-zinc-800 border-zinc-700 hover:bg-zinc-700"
              }`}
            >
              {state?.muted ? "已静音（点此恢复）" : "一键静音"}
            </button>
            <button
              onClick={() => sendCommand({ type: "interrupt" })}
              className="text-xs px-3 py-1.5 rounded bg-zinc-800 hover:bg-zinc-700 border border-zinc-700"
            >
              打断当前播报
            </button>
            <button
              onClick={() => sendCommand({ type: "trigger_observation" })}
              className="text-xs px-3 py-1.5 rounded bg-indigo-600 hover:bg-indigo-500 text-white"
            >
              触发一次观察
            </button>
          </div>
          <div className="flex gap-1.5">
            {CHATTINESS_OPTIONS.map((opt) => (
              <button
                key={opt.value}
                onClick={() => setChattiness(opt.value)}
                className={`text-xs px-2.5 py-1 rounded border ${
                  state?.chattiness === opt.value
                    ? "bg-indigo-500/25 border-indigo-400 text-indigo-200"
                    : "bg-zinc-950 border-zinc-800 text-zinc-400 hover:text-zinc-200"
                }`}
              >
                {opt.label}
              </button>
            ))}
          </div>

          {state?.ptt_config && (
            <div className="pt-2 border-t border-zinc-800 space-y-2 text-[11px]">
              <div className="flex items-center justify-between">
                <span className="text-zinc-400 flex items-center gap-1.5">
                  直接说话快捷键
                  {state.ptt_active && (
                    <span className="px-1.5 py-0.5 rounded bg-emerald-500/25 text-emerald-300 border border-emerald-500/40">
                      正在听你说...
                    </span>
                  )}
                </span>
                <div className="flex items-center gap-1.5">
                  <button
                    type="button"
                    onClick={() => setVadEnabled(!(state?.vad_enabled ?? false))}
                    className={`px-2 py-0.5 rounded border ${
                      state?.vad_enabled
                        ? "bg-emerald-500/20 border-emerald-500/50 text-emerald-200"
                        : "bg-zinc-950 border-zinc-800 text-zinc-400 hover:text-zinc-200"
                    }`}
                  >
                    {state?.vad_enabled ? "常开麦 VAD: 开" : "常开麦 VAD: 关"}
                  </button>
                  <button
                    type="button"
                    onClick={() =>
                      updatePttConfig({
                        ...state.ptt_config,
                        mode: state.ptt_config.mode === "hold" ? "toggle" : "hold",
                      })
                    }
                    className="px-2 py-0.5 rounded bg-zinc-950 border border-zinc-700 text-zinc-300 hover:border-zinc-500"
                  >
                    {state.ptt_config.mode === "hold" ? "按住说话" : "按一下开关"}
                  </button>
                  <button
                    type="button"
                    onClick={() =>
                      updatePttConfig({
                        ...state.ptt_config,
                        enabled: !state.ptt_config.enabled,
                      })
                    }
                    className={`px-2 py-0.5 rounded border ${
                      state.ptt_config.enabled
                        ? "bg-indigo-500/20 border-indigo-500/40 text-indigo-200"
                        : "bg-zinc-950 border-zinc-800 text-zinc-500"
                    }`}
                  >
                    {state.ptt_config.enabled ? "已启用" : "已禁用"}
                  </button>
                </div>
              </div>

              <div className="flex items-center gap-1.5">
                <span className="text-zinc-500 w-9 shrink-0">键盘</span>
                <select
                  value={state.ptt_config.keyboard_key?.linux_code ?? ""}
                  onChange={(e) => {
                    const code = Number(e.target.value);
                    const preset = KEYBOARD_PRESETS.find((k) => k.linux_code === code);
                    updatePttConfig({
                      ...state.ptt_config,
                      keyboard_key: preset ?? null,
                    });
                  }}
                  className="flex-1 bg-zinc-950 border border-zinc-800 rounded px-1.5 py-0.5 text-[11px]"
                >
                  <option value="">未绑定</option>
                  {state.ptt_config.keyboard_key &&
                    !KEYBOARD_PRESETS.some(
                      (k) => k.linux_code === state.ptt_config.keyboard_key?.linux_code
                    ) && (
                      <option value={state.ptt_config.keyboard_key.linux_code ?? ""}>
                        {state.ptt_config.keyboard_key.label}
                      </option>
                    )}
                  {KEYBOARD_PRESETS.map((k) => (
                    <option key={k.label} value={k.linux_code ?? ""}>
                      {k.label}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  onClick={() => startHotkeyCapture("keyboard")}
                  className="px-2 py-0.5 rounded bg-zinc-800 hover:bg-zinc-700 border border-zinc-700 shrink-0"
                >
                  {capturingHotkeyTarget === "keyboard" ? "请按键..." : "录制"}
                </button>
              </div>

              <div className="flex items-center gap-1.5">
                <span className="text-zinc-500 w-9 shrink-0">手柄</span>
                <select
                  value={state.ptt_config.gamepad_button?.linux_code ?? ""}
                  onChange={(e) => {
                    const code = Number(e.target.value);
                    const preset = GAMEPAD_PRESETS.find((g) => g.linux_code === code);
                    updatePttConfig({
                      ...state.ptt_config,
                      gamepad_button: preset ?? null,
                    });
                  }}
                  className="flex-1 bg-zinc-950 border border-zinc-800 rounded px-1.5 py-0.5 text-[11px]"
                >
                  <option value="">未绑定</option>
                  {state.ptt_config.gamepad_button &&
                    !GAMEPAD_PRESETS.some(
                      (g) => g.linux_code === state.ptt_config.gamepad_button?.linux_code
                    ) && (
                      <option value={state.ptt_config.gamepad_button.linux_code ?? ""}>
                        {state.ptt_config.gamepad_button.label}
                      </option>
                    )}
                  {GAMEPAD_PRESETS.map((g) => (
                    <option key={g.label} value={g.linux_code ?? ""}>
                      {g.label}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  onClick={() => startHotkeyCapture("gamepad")}
                  className="px-2 py-0.5 rounded bg-zinc-800 hover:bg-zinc-700 border border-zinc-700 shrink-0"
                >
                  {capturingHotkeyTarget === "gamepad" ? "请按手柄..." : "录制"}
                </button>
              </div>
            </div>
          )}
        </div>

        <div className="bg-zinc-900/70 border border-zinc-800 rounded-lg p-4 space-y-2.5 text-xs">
          <div className="flex items-center justify-between gap-2">
            <span className="text-zinc-400">看屏与输入融合感知</span>
            <button
              onClick={() => setCaptureEnabled(!(state?.vision?.capturing ?? false))}
              disabled={!state?.agent_connected}
              className={`px-2.5 py-1 rounded border text-[11px] disabled:opacity-40 ${
                state?.vision?.capturing
                  ? "bg-emerald-500/20 border-emerald-500/50 text-emerald-200 hover:bg-emerald-500/30"
                  : "bg-indigo-600 hover:bg-indigo-500 border-indigo-500 text-white"
              }`}
            >
              {state?.vision?.capturing ? "停止看屏" : "开启看屏"}
            </button>
          </div>

          <div className="flex gap-3 items-start">
            {state?.vision?.preview_b64 ? (
              <img
                src={`data:image/jpeg;base64,${state.vision.preview_b64}`}
                alt="capture preview"
                className="w-28 h-16 object-cover rounded border border-zinc-700 shrink-0"
              />
            ) : (
              <div className="w-28 h-16 rounded border border-dashed border-zinc-800 flex items-center justify-center text-[10px] text-zinc-500 shrink-0">
                {state?.vision?.capturing ? "等待画面..." : "未开启看屏"}
              </div>
            )}

            <div className="space-y-1 min-w-0 flex-1 text-[11px]">
              <div>
                节奏：
                <span className="text-indigo-300 font-medium">
                  {state?.vision ? PACE_LABELS[state.vision.local_pace_state] : "-"}
                </span>
                {state?.vision?.capturing && (
                  <span className="text-zinc-500 ml-1">
                    ({state.vision.width}×{state.vision.height})
                  </span>
                )}
              </div>
              <div className="text-zinc-400">
                帧差 {state?.vision?.motion_score.toFixed(3) ?? "0.000"} · 停滞{" "}
                {state?.vision?.stagnation_secs ?? 0}s
              </div>
              <div className="text-zinc-400 truncate" title={state?.vision?.input.status_hint}>
                操作：
                {state?.vision?.input.available
                  ? `${state.vision.input.events_per_sec}/s (空闲 ${state.vision.input.idle_secs}s)`
                  : "纯视觉降级"}
              </div>
              {state?.vision?.input.window_summary && (
                <div className="text-[10px] text-zinc-500 truncate">
                  近10s：
                  {Object.entries(state.vision.input.window_summary.key_counts)
                    .sort((a, b) => b[1] - a[1])
                    .slice(0, 4)
                    .map(([k, v]) => `${k}:${v}`)
                    .join(" · ") || "无按键"}
                </div>
              )}
            </div>
          </div>

          {state?.vision?.last_error && (
            <div className="text-[11px] text-rose-300 truncate" title={state.vision.last_error}>
              抓屏错误：{state.vision.last_error}
            </div>
          )}

          <div className="text-zinc-500 pt-1 border-t border-zinc-800 flex justify-between">
            <span>
              VLM：{config?.providers.vlm.model ?? "-"} (
              {config?.providers.vlm.api_key_status.has_key
                ? config.providers.vlm.api_key_status.source
                : "mock"}
              )
            </span>
            <span>
              Tokens {state?.session_input_tokens ?? 0}/{state?.session_output_tokens ?? 0}
            </span>
          </div>
        </div>
      </section>

      <section className="grid grid-cols-1 md:grid-cols-3 gap-4 flex-1">
        <div className="md:col-span-2 bg-zinc-900/70 border border-zinc-800 rounded-lg p-4 flex flex-col gap-3 min-h-[340px]">
          <div className="flex items-center justify-between gap-2">
            <div className="text-xs text-zinc-400">对话日志与攻略播报</div>
            {activity && (
              <div
                className={`text-[11px] px-2 py-0.5 rounded border ${
                  activity.isError
                    ? "bg-rose-950/60 border-rose-800 text-rose-200"
                    : activity.kind === "compaction"
                    ? "bg-emerald-950/60 border-emerald-800 text-emerald-200"
                    : "bg-indigo-950/60 border-indigo-800 text-indigo-200"
                }`}
              >
                {activity.label}
              </div>
            )}
          </div>
          <div className="flex-1 space-y-2.5 overflow-y-auto max-h-96 pr-1">
            {(state?.recent_messages ?? []).length === 0 ? (
              <div className="text-xs text-zinc-500 py-8 text-center">
                暂无对话。试试点击「触发一次观察」或在下方输入消息测试持久化与流式链路。
              </div>
            ) : (
              state?.recent_messages.map((msg) => (
                <div
                  key={msg.id}
                  className={`p-3 rounded-lg text-sm ${
                    msg.role === "user"
                      ? "bg-indigo-950/60 border border-indigo-800/60 ml-8"
                      : "bg-zinc-800/70 border border-zinc-700/60 mr-8"
                  }`}
                >
                  <div className="text-[11px] text-zinc-400 mb-1">
                    {msg.role === "user" ? "玩家" : "Game Companion"}
                  </div>
                  <div className="whitespace-pre-wrap">{msg.text}</div>
                </div>
              ))
            )}
          </div>

          <form onSubmit={handleSend} className="flex gap-2 pt-2 border-t border-zinc-800">
            <input
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              placeholder="输入消息（运行中发送会自动作为 Steering 中途插话）"
              className="flex-1 bg-zinc-950 border border-zinc-700 rounded px-3 py-2 text-sm focus:outline-none focus:border-indigo-400"
            />
            <button
              type="submit"
              disabled={!connected}
              className="bg-indigo-600 hover:bg-indigo-500 disabled:opacity-40 text-sm px-4 py-2 rounded font-medium"
            >
              发送
            </button>
          </form>
        </div>

        <div className="bg-zinc-900/70 border border-zinc-800 rounded-lg p-4 flex flex-col gap-3">
          <div className="text-xs text-zinc-400">逐层压缩记忆（零向量）</div>

          <div className="bg-zinc-950/80 border border-indigo-900/60 rounded p-2.5 space-y-1">
            <div className="text-[11px] text-indigo-300 font-medium">L2 游戏滚动总览</div>
            <div className="text-xs text-zinc-300 whitespace-pre-wrap">
              {state?.game_overview ?? "尚无 L2 总览（累积多条 L1 摘要后自动向上合并）"}
            </div>
          </div>

          <div className="text-[11px] text-zinc-400">L1 近期段落摘要</div>
          <div className="space-y-2 overflow-y-auto max-h-64 text-xs">
            {(state?.recent_summaries ?? []).length === 0 ? (
              <div className="text-zinc-500 py-4 text-center">尚无 L1 段落摘要</div>
            ) : (
              state?.recent_summaries.map((sum) => (
                <div
                  key={sum.id}
                  className="bg-zinc-950/70 border border-zinc-800 rounded p-2"
                >
                  <div className="text-[10px] text-zinc-500 mb-0.5">
                    {new Date(sum.created_at).toLocaleTimeString()} · 压缩自 {sum.source_count} 条
                  </div>
                  <div className="text-zinc-300">{sum.content}</div>
                </div>
              ))
            )}
          </div>
        </div>
      </section>
    </div>
  );
}
