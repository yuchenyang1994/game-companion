# Game Companion — 技术栈与架构选型

> 本文档记录项目已确认的平台定位、分布式/单机一体化架构、语音方案与技术栈基线。概念与产品设计见 [DESIGN.md](./DESIGN.md)。

---

## 1. 平台定位

- **专注 Linux 生态**：优先支持 **Linux 桌面（Wayland）** 与 **Steam Deck（SteamOS Gaming Mode & Desktop Mode）**，同时支持将推理服务部署到 **局域网台式 PC 或 NAS（Docker）**。
- **核心考量**：
  1. Linux / Steam Deck 游戏生态缺乏原生 AI 陪玩工具，差异化显著。
  2. 彻底统一底层采集与音频栈（PipeWire + Steam 本地只读数据），免去跨 Windows 维护成本。
  3. 严守 SteamOS 约束：**只读根文件系统**（数据与二进制全部落用户目录）、**16GB 统一内存与 4 核掌机 CPU 预算**。

---

## 2. 总体架构：Edge Agent ↔ Brain Server 解耦 + Tauri/Decky 薄前端

将系统拆为**三层完全解耦的组件**，所有通信走统一 **HTTP + WebSocket 协议**（不绑死 Tauri `invoke`）：

```text
┌──────────────────────────────────────────────────────────────┐
│  companion-agent（极轻边缘端，跑在游戏机 / Steam Deck，~20MB）  │
│  • PipeWire 抓屏 + 本地轻量环形帧缓冲 + 极轻帧差/触发初筛       │
│  • PipeWire 麦克风采集（含可选 WebRTC AEC）+ Silero VAD (2MB)  │
│  • 只读 /proc + Steam AppID 游戏识别 & 可选 evdev APM          │
│  • 本地音频播放器（VAD 触发 <50ms 瞬时清队列打断 Barge-in）     │
└────────────────────────────┬─────────────────────────────────┘
                             │ 本地进程内直连 / 局域网 WebSocket
                             ▼
┌──────────────────────────────────────────────────────────────┐
│  companion-server（大脑与推理中心，可跑在本机 / 台式 PC / NAS） │
│  • 模块化独立可配 Provider（每个能力单独切 本地/远程/云端）：    │
│    - STT:  本地 sherpa-onnx (SenseVoice) / 云端 ASR           │
│    - TTS:  本地 sherpa-onnx (Matcha/Kokoro/Piper) / 云端 TTS  │
│    - VLM:  云端 Flash/Lite 模型 / 本地 Ollama·vLLM            │
│    - 攻略: 联网搜索 API / NAS 自建 SearXNG / 本地 Wiki RAG     │
│  • 状态大脑：FSM、Silence-First 门控、Episodic Memory 记忆流   │
│  • 对外接口：统一 HTTP + WebSocket API（同时静态托管 web-ui）   │
└────────────────────────────┬─────────────────────────────────┘
                             │ HTTP / WebSocket
        ┌────────────────────┼────────────────────┐
        ▼                    ▼                    ▼
  [Linux 桌面端]       [手机 / 平板副屏]     [Steam Deck Gaming Mode]
  Tauri 2 桌面客户端    局域网浏览器扫码直连   Decky Loader 插件
  (系统托盘+加载web-ui) (详细攻略/调试面板)    (按 `...` 切模式/静音/摘要)
```

### 三种开箱即用的运行拓扑（同一份代码，配置随时切换）

1. **单机一体模式（桌面 PC 日常）**：Tauri 启动时同进程/同机拉起 `agent + server`，零网络损耗，开箱即用。
2. **掌机独立模式（Steam Deck 带出门）**：Steam Deck 本机同时跑 `agent + server`（可按需把 STT/TTS 切云端或保持本地轻量模型）。
3. **瘦客户端 offload 模式（Steam Deck 在家玩 3A 终极形态）**：Steam Deck 只跑 **~20MB、零 AI 负载的 `companion-agent`** + Decky 插件；把所有 **STT、TTS、读图、记忆流、攻略检索** 全部交给局域网内的 **台式 PC** 或 **NAS（Docker 一键部署 `companion-server` + `SearXNG`）**，掌机帧率与内存零损耗。

### 两条架构铁律

1. **业务通信统一走 HTTP + WebSocket**：Tauri IPC 只负责桌面壳特权动作（托盘、窗口、开机自启），确保 **Decky 插件** 与 **手机副屏** 零改造复用同一套协议和状态层。
2. **抓屏与音频采集全部下沉到 Rust `companion-agent`（PipeWire）**：既避开 Linux 下 WebKitGTK 对 `getDisplayMedia` / WebRTC 的兼容问题，也确保 Steam Deck Gaming Mode 无头运行零浏览器进程。

---

## 3. 规划目录结构（Monorepo + Cargo Workspace）

```text
game-companion/
├── crates/
│   ├── companion-protocol/   # 共享协议类型（Agent↔Server、UI↔Server、脱敏配置与游戏档案）
│   ├── companion-llm/        # 统一多供应商 LLM 客户端（基于 genai 0.7，对标 pi-ai）
│   ├── companion-agent-core/ # 事件驱动 Agent 主循环、ToolRegistry、Steering/Barge-in、L0->L1->L2 逐层压缩
│   ├── companion-store/      # SQLite (rusqlite bundled) 持久化层（设置与 Key、自建游戏库、追加日志、逐层摘要）
│   ├── companion-agent/      # 边缘采集与播放端（PipeWire 抓屏/音频/AEC、Silero VAD、本地播放）
│   ├── companion-server/     # 推理与大脑服务端（Axum API、可插拔 STT/TTS/Search、AgentSession 驱动、Docker 友好）
│   └── companion-cli/        # 统一单二进制入口（支持 --mode all / agent / server、--data-dir / --db-path）
├── packages/
│   ├── shared-client/        # 共享 TS 协议类型、WS/HTTP Client、Zustand Store
│   └── web-ui/               # React + Vite + Tailwind（Tauri 界面 & 手机/副屏网页）
└── apps/
    ├── desktop/              # Tauri 2 桌面壳（托盘、窗口管理、托管本机模式或直连远程 Server）
    └── decky-plugin/         # Steam Deck Decky 插件（复用 shared-client，@decky/ui 适配手柄）
```

---

## 4. 语音输入与 TTS 输出方案（本地优先、模块独立可配）

核心原则：**快、低占用、默认零云端依赖、支持按模块独立切换（本地 / 局域网 PC·NAS / 云端）**。

### 4.1 音频底层与打断（Edge Agent 侧）
- **PipeWire 采集与回声消除**：支持接入 PipeWire 原生 `module-echo-cancel`（WebRTC AEC3），解决音箱/Steam Deck 外放时的游戏声与 AI 自激回声问题；戴耳机时可直通跳过。
- **常驻本地 VAD（Silero VAD v5 ONNX，~2MB）**：始终留在游戏本机 `companion-agent` 侧，CPU 占用 <1%：
  - 检测到连续 ~200–300ms 人声立即在本地清空播放队列实现 **<50ms 瞬时打断（Barge-in）**，并通知 Server 取消后续 VLM/TTS 生成；
  - 说话停顿 ~600–800ms 后仅将有效人声切片（含前 300ms Pre-roll）发给 Server，极大节省局域网带宽与掌机电量。

### 4.2 统一本地语音推理引擎：`sherpa-onnx`（Server 侧，零 Python / 零 PyTorch）
使用 `sherpa-onnx` C API（Rust 极薄 FFI 封装）一套运行时统一搞定文本前端（中文分词/多音字/中英词典）与 ONNX CPU 推理：

| 能力 | 默认本地模型 | 体积 / 速度 | 独立可切换备选 |
| :--- | :--- | :--- | :--- |
| **STT (`SttProvider`)** | **`SenseVoice-Small (int8)`** | ~220 MB；5s 音频 ~150–300ms；**自带情绪/叹气标签** | 云端一句话 ASR（硅基流动 SenseVoice / Groq Whisper / 火山 ASR） |
| **TTS (`TtsProvider`)** | **`matcha-icefall-zh-en` + `vocos-16khz`** | ~80 MB；RTF ~0.1–0.2；**中英游戏术语混读快且清晰** | 本地 `kokoro-int8-multi-lang-v1_1`（音质更好）/ `vits-piper`（极限轻量）；云端 `edge-tts` / 豆包 / MiniMax / Fish Audio |

### 4.3 性能与延迟保障
- **流式按句抢跑**：VLM 流式吐字按标点（`，。！？`）立刻切句送 TTS 并发合成，首句通常 ~150–300ms 出声并边合成边播。
- **CPU 线程限流**：`sherpa-onnx` 推理显式限制 `num_threads`（如桌面 2–4、掌机 2）并使用低调度优先级（`nice` / `SCHED_BATCH`），闲时 0% CPU，不抢游戏主线程。
- **查攻略零死寂垫词**：触发慢脑联网查攻略时，立即播放本地预缓存短垫词（如“稍等，我瞄一眼攻略”）。

---

## 5. 完整技术栈清单

| 模块 | 选型 | 说明 |
| :--- | :--- | :--- |
| **桌面外壳** | **Tauri 2** | 轻量桌面壳，仅负责托盘、窗口与模式管理 |
| **前端与共享层** | **React + TypeScript + Vite + Tailwind CSS + Zustand** | `web-ui` 给 Tauri 与手机/副屏共用；Decky 插件复用 `shared-client` |
| **后端运行时 & 服务** | **Rust (`tokio` + `axum` + `serde` + `tracing`)** | 单二进制零外部运行时依赖；Server 支持 Docker 一键部署到 NAS |
| **画面采集 (`FrameSource`)** | **`ashpd` (含 `restore_token`) + GStreamer `pipewiresrc`**（桌面 & Gamescope）；`vision/backends/` 预留 Windows WGC | 跨平台 `FrameSource` Trait 隔离；2 FPS 信号 + 动态 1–2 FPS 720p 缓冲 + `inspect_screen_region` 按需 1080p 局部裁剪 |
| **图像前处理（纯 CPU）** | **`image` + `fast_image_resize`** | 64×36 缩图帧差、红/灰/黑突变、8×8 dHash 停滞检测与 SIMD 区域裁剪 |
| **音频采集 / 播放** | **PipeWire**（含可选 `module-echo-cancel`）+ **`cpal` / `rodio`** | 独立播放队列 + `turn_id` 取消令牌实现 <50ms 打断 |
| **本地语音引擎** | **`sherpa-onnx` C API (Rust FFI)** | 统一运行 Silero VAD + SenseVoice-Small + Matcha-TTS / Kokoro / Piper |
| **操作节奏感知 (`InputMonitor`)** | **Linux 只读 `/dev/input/event*` 零按键计数**；`input/backends/` 预留 Windows RawInput/XInput | 严守 Zero-Keylogging（只计频次与空闲秒数，绝不记录键码）；与画面融合构成 2×2 物理节奏 FSM，无权限/强反作弊自动降级纯视觉 |
| **Agent 底层引擎** | **`companion-llm` (`genai 0.7`) + `companion-agent-core`** | 对标 `pi-ai` + `pi-agent-core` 双层设计：30+ 原生 API 与任意 OpenAI 兼容网关、流式 Tool Use、Steering/Barge-in 打断、三层自动压缩（旧图剥离 + 旧工具折叠 + 滚动摘要） |
| **攻略检索** | **轻量搜索 API（Tavily / Brave / 自建 SearXNG）** | 作为 `AgentTool` 接入 `ToolRegistry`，按需触发不阻塞日常陪聊 |
| **本地持久化与记忆** | **`rusqlite` (`bundled`, WAL + `0600`)** | 零向量检索；5 张极简表（`settings / games / sessions / messages / summaries`），日志式追加 + `L0→L1→L2` 逐层压缩；API Key 支持 SQLite 落盘与环境变量双模式；游戏库只存 ID、展示名由 AI 生成并按画面/对话自动切换 |

---

## 6. 下一步待定项

- [ ] **MVP V0.1 最小闭环与阶段拆解**（先跑通哪几块、首测目标游戏）。
- [ ] **VLM 视觉模型实测**（选 5 张典型游戏截图盲测候选模型准确率与延迟）。
- [ ] **PipeWire 抓屏 PoC**（先验证桌面 Wayland Portal 抓帧，再验证 Steam Deck Gamescope 抓帧）。
