# Game Companion

一个“像朋友连麦坐在旁边看你打游戏”的 AI 游戏陪玩助手：能看懂游戏画面、主动自然搭话、随时语音接话与打断，并在卡关/需要时自动联网或查 Wiki 给出口语化攻略建议。

## 当前状态

- 阶段：基础脚手架已搭建并编译通过（Rust Workspace + React/TS 共享前端 + Tauri 2 + Decky 插件占位）
- 核心设计文档：[docs/DESIGN.md](./docs/DESIGN.md)
- 技术栈与架构选型：[docs/TECH_STACK.md](./docs/TECH_STACK.md)
- 示例配置：[config.example.toml](./config.example.toml)

## 快速启动（开发脚手架）

```bash
# 1. 仅启动单机无头服务（all 模式：同时跑 companion-server + companion-agent）
cargo run -p companion-cli -- --mode all

# 2. 启动前端控制台 / 手机副屏调试页（默认连接 http://127.0.0.1:38420）
npm run dev:web

# 3. 启动 Tauri 2 桌面客户端（自动内嵌本地 server + agent 并加载 web-ui）
npm run dev:desktop

# 4. 分离部署示例（PC/NAS 跑推理服务端，Steam Deck 跑瘦客户端）
cargo run -p companion-cli -- --mode server --bind 0.0.0.0:38420
cargo run -p companion-cli -- --mode agent --server-url ws://<PC_OR_NAS_IP>:38420/ws/agent
```

## 核心目标

- **主动而非被动**：不依赖每次按键唤起，通过本地事件感知 + Silence-First 门控，在合适时机主动聊两句，激战或剧情时自觉闭嘴。
- **真正看懂画面**：通过窗口上下文注入、短时序多帧缓冲、按需高清截图与局部裁剪，让轻量级廉价多模态模型也能准确读懂游戏状态。
- **低成本 & 低延迟**：不暴力推流、不抢本地游戏显卡显存，单晚游玩成本控制在几毛钱量级。
- **安全与 Linux 原生**：聚焦 Linux（Wayland 桌面与 Steam Deck / SteamOS），严守反作弊红线（只做系统级录屏/音频/只读统计，不碰游戏内存与渲染 Hook）。

## 下一步讨论

1. 确定 MVP V0.1 最小闭环范围与分阶段开发计划
2. 选定 1–2 款目标游戏实测 VLM 读图准确率与主动触发体感
3. 搭建 Cargo Workspace + 前端 Monorepo 基础脚手架
