export type RunMode = "all" | "agent" | "server";
export type Chattiness = "quiet" | "normal" | "chatty";
export type FsmState =
  | "idle"
  | "observing"
  | "combat_muted"
  | "cutscene_muted"
  | "listening"
  | "thinking"
  | "speaking";

export interface GameProfile {
  id: string;
  display_name?: string | null;
  notes: string;
  last_played_at: string;
}

export interface SummaryEntry {
  id: string;
  game_id: string;
  level: number;
  content: string;
  source_count: number;
  created_at: string;
}

export interface AudioInputDevice {
  id: string;
  label: string;
  is_default: boolean;
}

export interface ChatMessage {
  id: string;
  role: "user" | "assistant" | string;
  text: string;
  timestamp: string;
  guide_markdown: string | null;
}

export type LocalPaceState =
  | "static"
  | "active"
  | "combat_muted"
  | "cutscene_muted"
  | "menu_thinking"
  | "afk";

export interface InputWindowSummary {
  window_secs: number;
  per_second_counts: number[];
  key_counts: Record<string, number>;
}

export interface InputMetrics {
  available: boolean;
  device_count: number;
  events_per_sec: number;
  idle_secs: number;
  status_hint: string;
  privileged_helper_active?: boolean;
  portal_shortcut_trigger?: string | null;
  window_summary?: InputWindowSummary | null;
}

export interface VisionMetrics {
  capturing: boolean;
  backend: string;
  width: number;
  height: number;
  motion_score: number;
  mean_luma: number;
  red_tint_ratio: number;
  stagnation_secs: number;
  local_pace_state: LocalPaceState;
  input: InputMetrics;
  preview_b64?: string | null;
  last_error?: string | null;
}

export type PttMode = "hold" | "toggle";

export interface HotkeyBinding {
  label: string;
  linux_code?: number | null;
}

export interface PttConfig {
  enabled: boolean;
  mode: PttMode;
  keyboard_key?: HotkeyBinding | null;
  gamepad_button?: HotkeyBinding | null;
}

export interface CompanionState {
  run_mode: RunMode;
  fsm_state: FsmState;
  agent_connected: boolean;
  muted: boolean;
  chattiness: Chattiness;
  active_game: GameProfile;
  games: GameProfile[];
  active_session_id: string | null;
  session_input_tokens: number;
  session_output_tokens: number;
  turn_id: number;
  game_overview: string | null;
  recent_summaries: SummaryEntry[];
  recent_messages: ChatMessage[];
  vision?: VisionMetrics | null;
  ptt_active: boolean;
  vad_enabled: boolean;
  ptt_config: PttConfig;
  audio_input_devices?: AudioInputDevice[];
  selected_audio_input?: string | null;
}

export interface LocalModelInfo {
  id: string;
  kind: "stt" | "tts" | string;
  name: string;
  description: string;
  size_hint: string;
  status: "not_downloaded" | "downloading" | "extracting" | "ready" | "error";
  progress: number;
  downloaded_bytes: number;
  total_bytes: number | null;
  stage: string | null;
  error: string | null;
  local_runtime_enabled: boolean;
}

export interface SecretStatus {
  has_key: boolean;
  source: "sqlite" | "env" | "none" | string;
  masked: string | null;
}

export interface RedactedProvidersConfig {
  stt: {
    kind: string;
    model_dir: string | null;
    cloud_model: string | null;
    endpoint: string | null;
    api_key_env: string | null;
    api_key_status: SecretStatus;
    num_threads: number;
  };
  tts: {
    kind: string;
    model_dir: string | null;
    cloud_model: string | null;
    voice: string | null;
    speed?: number;
    endpoint: string | null;
    api_key_env: string | null;
    api_key_status: SecretStatus;
    num_threads: number;
  };
  vlm: {
    provider?: string | null;
    model: string;
    adapter: string | null;
    base_url: string | null;
    api_key_env: string | null;
    api_key_status: SecretStatus;
    compaction_model: string | null;
    reasoning_effort?: string | null;
    keep_recent_image_turns: number;
    max_messages_before_compact: number;
    max_l1_summaries_before_rollup: number;
  };
  search: {
    kind: string;
    base_url: string | null;
    api_key_env: string | null;
    api_key_status: SecretStatus;
  };
}

export interface ProvidersUpdatePayload {
  stt: {
    kind: string;
    model_dir: string | null;
    cloud_model: string | null;
    endpoint: string | null;
    api_key_env: string | null;
    api_key?: string | null;
    num_threads: number;
  };
  tts: {
    kind: string;
    model_dir: string | null;
    cloud_model: string | null;
    voice: string | null;
    speed?: number;
    endpoint: string | null;
    api_key_env: string | null;
    api_key?: string | null;
    num_threads: number;
  };
  vlm: {
    provider?: string | null;
    model: string;
    adapter: string | null;
    base_url: string | null;
    api_key_env: string | null;
    api_key?: string | null;
    compaction_model: string | null;
    reasoning_effort?: string | null;
    keep_recent_image_turns: number;
    max_messages_before_compact: number;
    max_l1_summaries_before_rollup: number;
  };
  search: {
    kind: string;
    base_url: string | null;
    api_key_env: string | null;
    api_key?: string | null;
  };
}

export interface RedactedAppConfig {
  mode: RunMode;
  server: {
    bind_addr: string;
    static_dir: string | null;
    data_dir: string | null;
    db_path: string | null;
  };
  agent: {
    server_url: string;
    enable_aec: boolean;
    chattiness: Chattiness;
  };
  providers: RedactedProvidersConfig;
}

export type UiCommand =
  | { type: "set_muted"; muted: boolean }
  | { type: "set_chattiness"; chattiness: Chattiness }
  | { type: "set_capture_enabled"; enabled: boolean }
  | { type: "set_vad_enabled"; enabled: boolean }
  | { type: "update_ptt_config"; ptt: PttConfig }
  | { type: "start_hotkey_capture"; target: "keyboard" | "gamepad" }
  | { type: "bind_wayland_shortcut" }
  | { type: "set_privileged_input_enabled"; enabled: boolean }
  | { type: "set_audio_input_device"; device_id: string | null }
  | { type: "refresh_audio_input_devices" }
  | { type: "switch_game"; game_id: string }
  | { type: "send_text_message"; text: string }
  | { type: "trigger_observation" }
  | { type: "interrupt" };

export type UiEvent =
  | { type: "state_snapshot"; state: CompanionState }
  | { type: "fsm_changed"; fsm_state: FsmState }
  | { type: "game_changed"; game: GameProfile }
  | { type: "games_updated"; games: GameProfile[] }
  | {
      type: "summaries_updated";
      game_overview: string | null;
      recent_summaries: SummaryEntry[];
    }
  | { type: "vision_status_updated"; metrics: VisionMetrics }
  | { type: "ptt_state_updated"; active: boolean; trigger_label: string }
  | { type: "ptt_config_updated"; ptt: PttConfig }
  | { type: "hotkey_captured"; target: string; binding: HotkeyBinding }
  | {
      type: "audio_input_devices_updated";
      devices: AudioInputDevice[];
      selected_device: string | null;
    }
  | { type: "message_added"; message: ChatMessage }
  | { type: "message_delta"; id: string; delta: string }
  | { type: "tool_call_started"; name: string; arguments: unknown }
  | {
      type: "tool_call_finished";
      name: string;
      summary: string;
      is_error: boolean;
    }
  | { type: "context_compacted"; removed_messages: number; summary: string }
  | { type: "error"; message: string };
