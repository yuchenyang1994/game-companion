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
  { label: "L3", linux_code: 0x13d },
  { label: "R3", linux_code: 0x13e },
  { label: "PadLB", linux_code: 0x136 },
  { label: "PadRB", linux_code: 0x137 },
  { label: "BackPaddle1", linux_code: 0x2c0 },
  { label: "BackPaddle2", linux_code: 0x2c1 },
];
