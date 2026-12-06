# Game Companion — Steam Deck Decky Plugin

此目录为 Steam Deck Gaming Mode 的 **Decky Loader** 插件占位模块。

## 设计原则

- 直接复用 `@game-companion/shared-client` 的协议类型、WebSocket Client 与状态 Store。
- 通过 HTTP / WebSocket 连接本机或局域网 PC / NAS 上运行的 `companion-server`。
- UI 层后续使用 `@decky/ui` 组件实现手柄友好操作（按 `...` 快捷菜单呼出：开关、静音、话痨档位、切换连接本地或 PC/NAS Server、查看最近播报摘要）。
