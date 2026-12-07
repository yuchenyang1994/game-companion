# Linux游戏陪玩助手

一个“像朋友连麦坐在旁边看你打游戏”的 Linux 原生 AI 游戏陪玩助手：能实时看懂游戏画面、判断激战/过场时机自动闭嘴或自然搭话、支持随时语音聊天与毫秒级打断，并在你卡关时防剧透联网查攻略。

> **设计原则**：优先深耕 **Linux 桌面（KDE Plasma Wayland）与 Steam Deck（SteamOS）**，同时支持局域网 PC/NAS 分离部署；严守**反作弊红线**——零内存读取、零 DLL 注入、零渲染管线 Hook，仅使用系统级录屏、音频与只读输入接口。

---

## 核心特性

- **原生 Wayland 观战看屏（不碰反作弊）**
  - 基于 XDG Desktop Portal + PipeWire + GStreamer 采集画面，自动保存 `restore_token` 减少重复授权弹窗。
  - 短时序关键帧缓冲 + 连麦默认 `960px` 低延迟配图；需要看小字装备/技能说明时，由 Agent 按需调用 `inspect_screen_region` 拉取局部高清图。
- **懂分寸的主动搭话与节奏感知**
  - 结合画面动态度、停滞时长与近 10 秒操作节奏的本地融合状态机：激战与播片过场自动静音，停顿/卡关或关键节点才自然开口，支持「安静 / 适中 / 话痨」三档调节。
- **本地离线语音 + 云端自由热切**
  - 内置 `sherpa-onnx` 离线语音识别（**SenseVoice-Small**，支持中英日韩粤 + 情绪标签）与按句流式语音合成（**Matcha-TTS + Vocos**），支持 `<10ms` 随时语音插话打断。
  - 语音设置页支持**本地模型 / 云端 API / 关闭**独立切换，以及**应用内一键下载与删除本地模型**（无需手填路径）。
- **PipeWire 物理麦直连防回音**
  - 支持在语音设置中直接选择麦克风输入设备；选中物理耳麦时通过 `pw-record --target 0` + `pw-link` 硬连硬件源，彻底绕过 EasyEffects 等虚拟混音回环导致的 AI 自言自语。
  - 同时支持**常开麦自动人声检测（VAD）**与**自定义按键说话（PTT，支持按住/切换两种模式）**。
- **Linux 分层零权限输入与快捷键**
  - **手柄零权限热插拔**：通过 `uaccess` 自动识别 Xbox / PlayStation / Steam Deck 等手柄，支持标准按键、十字键（D-Pad）与 LT/RT 扳机录制。
  - **Wayland 零权限全局键盘快捷键**：走 XDG Desktop Portal `GlobalShortcuts`。
  - **按需临时 Polkit (`pkexec`) 只读辅助进程**：仅在需要键鼠操作频率统计或鼠标侧键全局触发时手动开启，只传游戏白名单计数、绝不记录打字序列，关闭软件即刻自动销毁。
- **多供应商 VLM + 在线拉模型 + 思考深度控制**
  - 内置 **19 个主流供应商预设**（Command Code、OpenCode Go/Zen、Google Gemini、OpenAI、Anthropic、DeepSeek、Kimi / Kimi Code、MiniMax、智谱 GLM / Coding Plan、通义千问、OpenRouter、硅基流动、Ollama 及自定义 OpenAI / Anthropic 兼容网关）。
  - 支持一键实时拉取当前供应商的可用模型列表，并可独立配置 **思考深度（`none / minimal / low / medium / high`）**，显著降低响应延迟与 Token 消耗。
- **防剧透联网查攻略 & 分层游戏记忆**
  - 内置 **Tavily / SearXNG / Brave / 博查 Bocha** 4 种搜索后端与带 SSRF 防护的攻略网页正文提取工具。
  - 本地 SQLite（`0600` 权限）按游戏档案隔离会话与记忆：自动完成 `L0 短期对话 → L1 段落摘要 → L2 游戏滚动总览` 压缩。
- **暗色桌面控制台 + 透明悬浮窗（Overlay HUD）**
  - 基于 Tauri 2 + React + shadcn/ui（Radix UI + Tailwind v4），拆分为「直播陪玩 / 游戏档案 / 系统设置」三视图，并提供透明无边框、可鼠标穿透的字幕悬浮窗。

---

## 项目结构

```text
game-companion/
├── crates/
│   ├── companion-protocol/     # 共享配置、状态与 WebSocket 协议定义
│   ├── companion-llm/          # 基于 genai 的统一多供应商流式 VLM 客户端
│   ├── companion-agent-core/   # Agent 主循环、工具调用、上下文分层压缩
│   ├── companion-store/        # SQLite 持久化（游戏档案、会话、摘要、设置）
│   ├── companion-server/       # 核心大脑服务、HTTP/WS API、STT/TTS、攻略搜索、模型管理
│   ├── companion-agent/        # 本机边缘采集（PipeWire 抓屏/录麦、evdev/Portal/Polkit、音频播放）
│   └── companion-cli/          # 命令行入口（支持 all / server / agent 分离运行）
├── apps/
│   ├── desktop/                # Tauri 2 桌面客户端 + 透明 Overlay 悬浮窗
│   └── decky-plugin/           # Steam Deck Decky 插件占位
├── packages/
│   ├── shared-client/          # WebSocket / REST 共享客户端与 Zustand Store
│   └── web-ui/                 # React + TypeScript + shadcn/ui 前端界面
├── scripts/
│   └── download-models.sh      # 本地 STT / TTS 模型命令行下载脚本（可选）
└── docs/
    ├── DESIGN.md               # 产品与交互架构设计
    └── TECH_STACK.md           # 技术栈与模块选型说明
```

---

## 环境依赖（Linux）

- **工具链**：Rust（edition 2024）、Node.js 20+ / npm
- **运行库**：
  - PipeWire（含 `pw-record`、`pw-link`、`pactl`）
  - GStreamer（含 `pipewiresrc` 插件，用于 Wayland 屏幕采集）
  - WebKitGTK 4.1 / GTK3（Tauri 2 桌面壳依赖）

以 Arch / CachyOS 为例：
```bash
sudo pacman -S --needed pipewire pipewire-pulse wireplumber gstreamer gst-plugins-base gst-plugins-good webkit2gtk-4.1
```

---

## 快速开始

### 1. 安装前端依赖并构建 Web 界面

```bash
npm install
npm run build:web
```

### 2. 编译可选的 Polkit 键鼠只读辅助进程（可选）

如果你只用手柄或 Wayland 键盘快捷键，可以跳过此步；如需键鼠频率统计或鼠标侧键全局连麦，先编译辅助进程：

```bash
cargo build -p companion-agent --bin companion-input-helper
```

### 3. 启动桌面端（内置本地离线语音 + 内嵌服务端）

```bash
cargo run -p game-companion-desktop --features local-sherpa,tauri/custom-protocol
```

> **开发热重载模式**：如需边改前端边调试，可运行 `npm run dev:desktop -- --features local-sherpa`。

### 4. 首次使用配置

1. 打开左侧 **系统设置 → AI 与攻略**：选择你的视觉大模型供应商（如 Command Code / Gemini / OpenAI / 智谱 / 通义千问等），填入 API Key，点 **「拉取在线模型」** 挑选多模态模型；思考模型建议将「思考深度」设为 **关闭 (`none`)** 或 **低 (`low`)** 以获得最低延迟，点击 **保存并热生效**。
2. 打开 **语音 (STT / TTS)**：
   - 在顶部 **麦克风与收音** 选择你的物理耳麦（可绕过 EasyEffects 回声）；
   - 在 STT / TTS 卡片下直接点击 **「下载模型」** 即可自动拉取并启用离线 SenseVoice 与 Matcha-TTS（也可随时切至云端 API）。
3. 切回 **直播陪玩** 主页，点击右上角 **「开启看屏」** 选中游戏窗口，即可边打游戏边连麦！

---

## 分离部署（PC / NAS 推理 + Steam Deck 瘦客户端）

支持将推理与模型放在局域网高性能 PC / NAS 上，掌机或轻薄本仅跑轻量采集端：

```bash
# PC / NAS 端运行大脑服务端（可同时访问 http://<IP>:38420 使用 Web 控制台）
cargo run -p companion-cli --features companion-server/local-sherpa -- --mode server --bind 0.0.0.0:38420

# 游戏机 / Steam Deck 端仅运行边缘采集 Agent
cargo run -p companion-cli -- --mode agent --server-url ws://<PC_OR_NAS_IP>:38420/ws/agent
```

---

## KDE Plasma Wayland 悬浮窗置顶提示

Wayland 协议默认不允许普通应用窗口强制置顶。在 KDE Plasma 6 上只需配一条窗口规则即可永久置顶：

1. 打开 **系统设置 → 窗口管理 → 窗口规则 → 添加新规则**；
2. **窗口标题**：`精确匹配` → `Game Companion Overlay`；
3. 添加属性：
   - **保持在其他窗口之上** → `强制` → `是`
   - **接受焦点** → `强制` → `否`（防抢游戏焦点，拖动位置时临时关闭）
4. 游戏画面选择 **无边框全屏（Borderless Windowed）**，字幕即可稳定浮在游戏最前。

---

## 开源协议

MIT License
