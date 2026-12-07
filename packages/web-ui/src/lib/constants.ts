import type {
  Chattiness,
  FsmState,
  HotkeyBinding,
  LocalPaceState,
} from "@game-companion/shared-client";

export const CHATTINESS_OPTIONS: { value: Chattiness; label: string; hint: string }[] = [
  { value: "quiet", label: "安静", hint: "仅重大节点或你开口时搭话" },
  { value: "normal", label: "适中", hint: "像朋友连麦，冷场偶尔聊天" },
  { value: "chatty", label: "话痨", hint: "高频吐槽与实时互动" },
];

export const PACE_LABELS: Record<LocalPaceState, string> = {
  static: "静态待机",
  active: "活跃游玩",
  combat_muted: "激战静音",
  cutscene_muted: "过场播片静音",
  menu_thinking: "停顿 / 菜单思考",
  afk: "离席挂机",
};

export const FSM_META: Record<
  FsmState,
  { label: string; dotClass: string; badgeVariant: "default" | "secondary" | "success" | "warning" | "info" | "outline" }
> = {
  idle: { label: "待机", dotClass: "bg-zinc-500", badgeVariant: "outline" },
  observing: { label: "正在观战", dotClass: "bg-sky-400", badgeVariant: "info" },
  combat_muted: { label: "激战静音", dotClass: "bg-amber-400", badgeVariant: "warning" },
  cutscene_muted: { label: "过场静音", dotClass: "bg-amber-400", badgeVariant: "warning" },
  listening: { label: "正在听你说", dotClass: "bg-emerald-400 animate-pulse", badgeVariant: "success" },
  thinking: { label: "思考中", dotClass: "bg-indigo-400 animate-pulse", badgeVariant: "default" },
  speaking: { label: "播报中", dotClass: "bg-violet-400 animate-pulse", badgeVariant: "default" },
};

export const KEYBOARD_PRESETS: HotkeyBinding[] = [
  { label: "RightAlt", linux_code: 100 },
  { label: "F8", linux_code: 66 },
  { label: "F9", linux_code: 67 },
  { label: "RightCtrl", linux_code: 97 },
  { label: "Grave(`)", linux_code: 41 },
  { label: "CapsLock", linux_code: 58 },
  { label: "MouseSide1", linux_code: 0x113 },
  { label: "MouseSide2", linux_code: 0x114 },
];

export const GAMEPAD_PRESETS: HotkeyBinding[] = [
  { label: "PadSelect", linux_code: 0x13a },
  { label: "PadStart", linux_code: 0x13b },
  { label: "L3", linux_code: 0x13d },
  { label: "R3", linux_code: 0x13e },
  { label: "PadLB", linux_code: 0x136 },
  { label: "PadRB", linux_code: 0x137 },
  { label: "PadLT", linux_code: 0x138 },
  { label: "PadRT", linux_code: 0x139 },
  { label: "DPadUp", linux_code: 0x220 },
  { label: "DPadDown", linux_code: 0x221 },
  { label: "DPadLeft", linux_code: 0x222 },
  { label: "DPadRight", linux_code: 0x223 },
  { label: "PadA", linux_code: 0x130 },
  { label: "PadB", linux_code: 0x131 },
  { label: "PadX", linux_code: 0x133 },
  { label: "PadY", linux_code: 0x134 },
  { label: "BackPaddle1", linux_code: 0x2c0 },
  { label: "BackPaddle2", linux_code: 0x2c1 },
];

export interface VlmProviderPreset {
  id: string;
  label: string;
  adapter: string;
  protocolLabel: string;
  defaultBaseUrl: string;
  baseUrlPlaceholder: string;
  defaultModel: string;
  suggestedModels: string[];
  requiresApiKey: boolean;
  hint: string;
}

export const VLM_PROVIDER_PRESETS: VlmProviderPreset[] = [
  {
    id: "gemini",
    label: "Google Gemini",
    adapter: "gemini",
    protocolLabel: "Gemini 原生",
    defaultBaseUrl: "",
    baseUrlPlaceholder: "留空走官方默认，或填反向代理地址",
    defaultModel: "gemini-2.5-flash",
    suggestedModels: ["gemini-2.5-flash", "gemini-2.5-pro", "gemini-2.0-flash"],
    requiresApiKey: true,
    hint: "原生多模态视觉快且性价比高，默认直连 Google Gemini API。",
  },
  {
    id: "openai",
    label: "OpenAI",
    adapter: "openai",
    protocolLabel: "OpenAI 协议",
    defaultBaseUrl: "",
    baseUrlPlaceholder: "默认 https://api.openai.com/v1（可留空）",
    defaultModel: "gpt-4.1-mini",
    suggestedModels: ["gpt-4.1-mini", "gpt-4o-mini", "gpt-4.1", "gpt-4o"],
    requiresApiKey: true,
    hint: "使用 OpenAI 官方或兼容代理，推荐 gpt-4.1-mini / gpt-4o-mini。",
  },
  {
    id: "anthropic",
    label: "Anthropic (Claude)",
    adapter: "anthropic",
    protocolLabel: "Anthropic 协议",
    defaultBaseUrl: "",
    baseUrlPlaceholder: "默认 https://api.anthropic.com/v1（可留空）",
    defaultModel: "claude-sonnet-4-5",
    suggestedModels: [
      "claude-sonnet-4-5",
      "claude-haiku-4-5",
      "claude-3-7-sonnet-latest",
    ],
    requiresApiKey: true,
    hint: "支持 Claude 原生视觉与工具调用，亦可填兼容代理 Base URL。",
  },
  {
    id: "command_code",
    label: "Command Code",
    adapter: "openai",
    protocolLabel: "OpenAI 协议",
    defaultBaseUrl: "https://api.commandcode.ai/provider/v1",
    baseUrlPlaceholder: "https://api.commandcode.ai/provider/v1",
    defaultModel: "gemini-2.5-flash",
    suggestedModels: [
      "gemini-2.5-flash",
      "gpt-4.1-mini",
      "kimi-k2.5",
      "glm-5",
      "minimax-m2.5",
    ],
    requiresApiKey: true,
    hint: "Command Code Provider API（OpenAI 协议，用于 GPT / Gemini / Kimi / GLM / MiniMax 等；Claude 请选下方 Command Code Claude）。",
  },
  {
    id: "command_code_anthropic",
    label: "Command Code (Claude)",
    adapter: "anthropic",
    protocolLabel: "Anthropic 协议",
    defaultBaseUrl: "https://api.commandcode.ai/provider/v1",
    baseUrlPlaceholder: "https://api.commandcode.ai/provider/v1",
    defaultModel: "claude-sonnet-4-5",
    suggestedModels: ["claude-sonnet-4-5", "claude-haiku-4-5", "claude-opus-4-5"],
    requiresApiKey: true,
    hint: "Command Code Provider API 的 Anthropic Messages 路由（/provider/v1/messages），专用于 Claude 系列模型。",
  },
  {
    id: "opencode_go",
    label: "OpenCode Go",
    adapter: "openai",
    protocolLabel: "OpenAI 协议",
    defaultBaseUrl: "https://opencode.ai/zen/go/v1",
    baseUrlPlaceholder: "https://opencode.ai/zen/go/v1",
    defaultModel: "glm-5",
    suggestedModels: ["glm-5", "kimi-k2.5", "minimax-m2.5", "qwen3.5-plus"],
    requiresApiKey: true,
    hint: "OpenCode Go 订阅网关，模型名可按套餐内实际可用列表自由修改。",
  },
  {
    id: "opencode_zen",
    label: "OpenCode Zen",
    adapter: "openai",
    protocolLabel: "OpenAI 协议",
    defaultBaseUrl: "https://opencode.ai/zen/v1",
    baseUrlPlaceholder: "https://opencode.ai/zen/v1",
    defaultModel: "kimi-k2.5",
    suggestedModels: [
      "kimi-k2.5",
      "glm-5",
      "minimax-m2.5",
      "claude-sonnet-4-5",
    ],
    requiresApiKey: true,
    hint: "OpenCode Zen 按量 / 免费模型网关（OpenAI 兼容协议）。",
  },
  {
    id: "deepseek",
    label: "DeepSeek",
    adapter: "deepseek",
    protocolLabel: "DeepSeek / OpenAI",
    defaultBaseUrl: "",
    baseUrlPlaceholder: "默认 https://api.deepseek.com（可留空）",
    defaultModel: "deepseek-chat",
    suggestedModels: ["deepseek-chat", "deepseek-reasoner"],
    requiresApiKey: true,
    hint: "DeepSeek 官方对话模型侧重纯文本推理；若需强截图视觉分析，建议选多模态模型。",
  },
  {
    id: "kimi",
    label: "Kimi (Moonshot)",
    adapter: "openai",
    protocolLabel: "OpenAI 协议",
    defaultBaseUrl: "https://api.moonshot.cn/v1",
    baseUrlPlaceholder: "https://api.moonshot.cn/v1",
    defaultModel: "kimi-k2.5",
    suggestedModels: [
      "kimi-k2.5",
      "moonshot-v1-8k-vision-preview",
      "moonshot-v1-32k-vision-preview",
    ],
    requiresApiKey: true,
    hint: "国内默认 api.moonshot.cn/v1；海外账号可将 Base URL 改为 https://api.moonshot.ai/v1。",
  },
  {
    id: "kimi_code",
    label: "Kimi Code (Coding Plan)",
    adapter: "openai",
    protocolLabel: "OpenAI 协议",
    defaultBaseUrl: "https://api.kimi.com/coding/v1",
    baseUrlPlaceholder: "https://api.kimi.com/coding/v1",
    defaultModel: "kimi-for-coding",
    suggestedModels: ["kimi-for-coding", "kimi-k2.5"],
    requiresApiKey: true,
    hint: "Kimi Coding Plan 专属端点（海外可改为 https://api.kimi.ai/coding/v1）。",
  },
  {
    id: "minimax",
    label: "MiniMax",
    adapter: "openai",
    protocolLabel: "OpenAI 协议",
    defaultBaseUrl: "https://api.minimaxi.com/v1",
    baseUrlPlaceholder: "https://api.minimaxi.com/v1",
    defaultModel: "MiniMax-M2.5",
    suggestedModels: ["MiniMax-M2.5", "MiniMax-Text-01", "MiniMax-M1"],
    requiresApiKey: true,
    hint: "国内默认 api.minimaxi.com/v1；海外版请改为 https://api.minimax.io/v1。",
  },
  {
    id: "glm",
    label: "智谱 GLM",
    adapter: "openai",
    protocolLabel: "OpenAI 协议",
    defaultBaseUrl: "https://open.bigmodel.cn/api/paas/v4",
    baseUrlPlaceholder: "https://open.bigmodel.cn/api/paas/v4",
    defaultModel: "glm-4.6v-flash",
    suggestedModels: ["glm-4.6v-flash", "glm-4.6v", "glm-4.5v", "glm-4v-flash"],
    requiresApiKey: true,
    hint: "智谱标准 API，GLM-4.6V-Flash / GLM-4V-Flash 原生支持游戏画面视觉；海外可改为 https://api.z.ai/api/paas/v4。",
  },
  {
    id: "glm_coding",
    label: "智谱 GLM Coding Plan",
    adapter: "openai",
    protocolLabel: "OpenAI 协议",
    defaultBaseUrl: "https://open.bigmodel.cn/api/coding/paas/v4",
    baseUrlPlaceholder: "https://open.bigmodel.cn/api/coding/paas/v4",
    defaultModel: "glm-4.7",
    suggestedModels: ["glm-4.7", "glm-4.6v", "glm-5"],
    requiresApiKey: true,
    hint: "智谱 Coding Plan 专属端点（海外可改为 https://api.z.ai/api/coding/paas/v4）。",
  },
  {
    id: "qwen",
    label: "通义千问 (阿里云百炼)",
    adapter: "openai",
    protocolLabel: "OpenAI 协议",
    defaultBaseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    baseUrlPlaceholder: "https://dashscope.aliyuncs.com/compatible-mode/v1",
    defaultModel: "qwen-vl-max",
    suggestedModels: [
      "qwen-vl-max",
      "qwen-vl-plus",
      "qwen2.5-vl-72b-instruct",
    ],
    requiresApiKey: true,
    hint: "阿里云百炼 OpenAI 兼容接口，支持通义千问系列原生视觉模型。",
  },
  {
    id: "openrouter",
    label: "OpenRouter",
    adapter: "openai",
    protocolLabel: "OpenAI 协议",
    defaultBaseUrl: "https://openrouter.ai/api/v1",
    baseUrlPlaceholder: "https://openrouter.ai/api/v1",
    defaultModel: "google/gemini-2.5-flash",
    suggestedModels: [
      "google/gemini-2.5-flash",
      "anthropic/claude-sonnet-4.5",
      "openai/gpt-4.1-mini",
    ],
    requiresApiKey: true,
    hint: "单 Key 聚合全球多模态模型，模型名带供应商前缀（如 google/gemini-2.5-flash）。",
  },
  {
    id: "siliconflow",
    label: "硅基流动 (SiliconFlow)",
    adapter: "openai",
    protocolLabel: "OpenAI 协议",
    defaultBaseUrl: "https://api.siliconflow.cn/v1",
    baseUrlPlaceholder: "https://api.siliconflow.cn/v1",
    defaultModel: "Qwen/Qwen2.5-VL-72B-Instruct",
    suggestedModels: [
      "Qwen/Qwen2.5-VL-72B-Instruct",
      "Qwen/Qwen2.5-VL-32B-Instruct",
      "Pro/Qwen/Qwen2.5-VL-7B-Instruct",
    ],
    requiresApiKey: true,
    hint: "国内直连高速推理平台，支持 Qwen-VL 等多模态模型。",
  },
  {
    id: "ollama",
    label: "Ollama (本机 / 局域网)",
    adapter: "ollama",
    protocolLabel: "Ollama 本地",
    defaultBaseUrl: "http://127.0.0.1:11434/v1",
    baseUrlPlaceholder: "http://127.0.0.1:11434/v1",
    defaultModel: "qwen2.5vl:7b",
    suggestedModels: ["qwen2.5vl:7b", "qwen2.5vl:32b", "gemma3:12b"],
    requiresApiKey: false,
    hint: "完全本地或局域网运行，无需 API Key（请先 ollama pull 对应视觉模型）。",
  },
  {
    id: "custom_openai",
    label: "自定义 OpenAI 兼容网关",
    adapter: "openai",
    protocolLabel: "OpenAI 协议",
    defaultBaseUrl: "",
    baseUrlPlaceholder: "如 https://your-gateway.example/v1",
    defaultModel: "",
    suggestedModels: [],
    requiresApiKey: true,
    hint: "兼容任意 OpenAI Chat Completions 协议网关（OneAPI / NewAPI / vLLM / Coding Plan 等）。",
  },
  {
    id: "custom_anthropic",
    label: "自定义 Anthropic 兼容网关",
    adapter: "anthropic",
    protocolLabel: "Anthropic 协议",
    defaultBaseUrl: "",
    baseUrlPlaceholder: "如 https://your-gateway.example/v1",
    defaultModel: "",
    suggestedModels: [],
    requiresApiKey: true,
    hint: "兼容任意 Anthropic Messages 协议端点（如 Claude Code 中转 / Coding Plan Anthropic 端点）。",
  },
];

export function inferVlmProviderId(vlm: {
  provider?: string | null;
  adapter?: string | null;
  base_url?: string | null;
  model: string;
}): string {
  if (vlm.provider && VLM_PROVIDER_PRESETS.some((p) => p.id === vlm.provider)) {
    return vlm.provider;
  }
  const url = (vlm.base_url ?? "").toLowerCase();
  const model = vlm.model.toLowerCase();
  const adapter = (vlm.adapter ?? "").toLowerCase();

  if (url.includes("commandcode.ai")) {
    return adapter === "anthropic" ? "command_code_anthropic" : "command_code";
  }
  if (url.includes("opencode.ai/zen/go")) return "opencode_go";
  if (url.includes("opencode.ai/zen")) return "opencode_zen";
  if (url.includes("kimi.com/coding") || url.includes("kimi.ai/coding")) return "kimi_code";
  if (url.includes("moonshot")) return "kimi";
  if (url.includes("minimax")) return "minimax";
  if (url.includes("bigmodel.cn/api/coding") || url.includes("z.ai/api/coding")) return "glm_coding";
  if (url.includes("bigmodel.cn") || url.includes("api.z.ai")) return "glm";
  if (url.includes("dashscope")) return "qwen";
  if (url.includes("openrouter.ai")) return "openrouter";
  if (url.includes("siliconflow")) return "siliconflow";
  if (adapter === "ollama" || url.includes("11434") || model.startsWith("ollama::")) return "ollama";
  if (adapter === "anthropic" && url) return "custom_anthropic";
  if (adapter === "anthropic" || model.includes("claude")) return "anthropic";
  if (adapter === "deepseek" || url.includes("deepseek") || model.includes("deepseek")) return "deepseek";
  if (adapter === "gemini" || model.includes("gemini")) return "gemini";
  if (url) return "custom_openai";
  if (adapter === "openai" || model.startsWith("gpt-")) return "openai";
  return "gemini";
}
