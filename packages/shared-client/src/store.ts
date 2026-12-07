import { create } from "zustand";
import { CompanionClient } from "./client";
import type {
  Chattiness,
  CompanionState,
  LocalModelInfo,
  ProvidersUpdatePayload,
  PttConfig,
  RedactedAppConfig,
  UiCommand,
  UiEvent,
} from "./types";

export interface ActivityBanner {
  kind: "tool" | "compaction";
  label: string;
  isError?: boolean;
}

interface CompanionStore {
  serverOrigin: string;
  connected: boolean;
  state: CompanionState | null;
  config: RedactedAppConfig | null;
  models: LocalModelInfo[];
  activity: ActivityBanner | null;
  capturingHotkeyTarget: "keyboard" | "gamepad" | null;
  lastError: string | null;
  client: CompanionClient | null;
  connect: (origin?: string) => void;
  disconnect: () => void;
  sendCommand: (cmd: UiCommand) => void;
  setMuted: (muted: boolean) => void;
  setChattiness: (chattiness: Chattiness) => void;
  setCaptureEnabled: (enabled: boolean) => void;
  setVadEnabled: (enabled: boolean) => void;
  updatePttConfig: (ptt: PttConfig) => void;
  startHotkeyCapture: (target: "keyboard" | "gamepad") => void;
  bindWaylandShortcut: () => void;
  setPrivilegedInputEnabled: (enabled: boolean) => void;
  setAudioInputDevice: (deviceId: string | null) => void;
  refreshAudioInputDevices: () => void;
  switchGame: (gameId: string) => void;
  createGame: (id: string, notes?: string) => Promise<void>;
  deleteGame: (id: string) => Promise<void>;
  saveProviders: (payload: ProvidersUpdatePayload) => Promise<void>;
  fetchModels: () => Promise<void>;
  downloadModel: (id: string) => Promise<void>;
  deleteModel: (id: string) => Promise<void>;
  fetchVlmModels: (params: {
    adapter?: string | null;
    base_url?: string | null;
    api_key?: string | null;
  }) => Promise<string[]>;
}

const DEFAULT_ORIGIN = "http://127.0.0.1:38420";

export const useCompanionStore = create<CompanionStore>((set, get) => ({
  serverOrigin: DEFAULT_ORIGIN,
  connected: false,
  state: null,
  config: null,
  models: [],
  activity: null,
  capturingHotkeyTarget: null,
  lastError: null,
  client: null,

  connect: (origin) => {
    const targetOrigin = origin ?? get().serverOrigin;
    get().client?.disconnect();

    const client = new CompanionClient(targetOrigin);
    set({ serverOrigin: targetOrigin, client, lastError: null });

    client.connect(
      (event: UiEvent) => {
        set((prev) => {
          switch (event.type) {
            case "state_snapshot":
              return { state: event.state };
            case "fsm_changed":
              return prev.state
                ? { state: { ...prev.state, fsm_state: event.fsm_state } }
                : prev;
            case "game_changed":
              return prev.state
                ? { state: { ...prev.state, active_game: event.game } }
                : prev;
            case "games_updated":
              return prev.state
                ? { state: { ...prev.state, games: event.games } }
                : prev;
            case "summaries_updated":
              return prev.state
                ? {
                    state: {
                      ...prev.state,
                      game_overview: event.game_overview,
                      recent_summaries: event.recent_summaries,
                    },
                  }
                : prev;
            case "vision_status_updated":
              return prev.state
                ? { state: { ...prev.state, vision: event.metrics } }
                : prev;
            case "ptt_state_updated":
              return prev.state
                ? { state: { ...prev.state, ptt_active: event.active } }
                : prev;
            case "ptt_config_updated":
              return prev.state
                ? {
                    capturingHotkeyTarget: null,
                    state: { ...prev.state, ptt_config: event.ptt },
                  }
                : { capturingHotkeyTarget: null };
            case "hotkey_captured":
              return { capturingHotkeyTarget: null };
            case "audio_input_devices_updated":
              return prev.state
                ? {
                    state: {
                      ...prev.state,
                      audio_input_devices: event.devices,
                      selected_audio_input: event.selected_device,
                    },
                  }
                : prev;
            case "message_added":
              return prev.state
                ? {
                    activity: null,
                    state: {
                      ...prev.state,
                      recent_messages: [
                        ...prev.state.recent_messages.slice(-59),
                        event.message,
                      ],
                    },
                  }
                : prev;
            case "message_delta":
              return prev.state
                ? {
                    state: {
                      ...prev.state,
                      recent_messages: prev.state.recent_messages.map((m) =>
                        m.id === event.id
                          ? { ...m, text: m.text + event.delta }
                          : m
                      ),
                    },
                  }
                : prev;
            case "tool_call_started":
              return {
                activity: {
                  kind: "tool",
                  label: `正在调用工具：${event.name}...`,
                },
              };
            case "tool_call_finished":
              return {
                activity: {
                  kind: "tool",
                  label: `${event.name}：${event.summary}`,
                  isError: event.is_error,
                },
              };
            case "context_compacted":
              return {
                activity: {
                  kind: "compaction",
                  label: `已压缩 ${event.removed_messages} 条对话 → L1 摘要`,
                },
              };
            case "error":
              return { lastError: event.message };
          }
        });
      },
      (connected) => {
        set({ connected });
        if (connected) {
          client
            .fetchConfig()
            .then((config) => set({ config }))
            .catch(() => {});
          client
            .fetchModels()
            .then((models) => set({ models }))
            .catch(() => {});
        }
      }
    );
  },

  disconnect: () => {
    get().client?.disconnect();
    set({ client: null, connected: false });
  },

  sendCommand: (cmd) => {
    get().client?.send(cmd);
  },

  setMuted: (muted) => {
    get().client?.send({ type: "set_muted", muted });
  },

  setChattiness: (chattiness) => {
    get().client?.send({ type: "set_chattiness", chattiness });
  },

  setCaptureEnabled: (enabled: boolean) => {
    get().client?.send({ type: "set_capture_enabled", enabled });
  },

  setVadEnabled: (enabled) => {
    get().client?.send({ type: "set_vad_enabled", enabled });
  },

  updatePttConfig: (ptt) => {
    get().client?.send({ type: "update_ptt_config", ptt });
  },

  startHotkeyCapture: (target) => {
    set({ capturingHotkeyTarget: target });
    get().client?.send({ type: "start_hotkey_capture", target });
    setTimeout(() => {
      if (get().capturingHotkeyTarget === target) {
        set({ capturingHotkeyTarget: null });
      }
    }, 6500);
  },

  bindWaylandShortcut: () => {
    get().client?.send({ type: "bind_wayland_shortcut" });
  },

  setPrivilegedInputEnabled: (enabled) => {
    get().client?.send({ type: "set_privileged_input_enabled", enabled });
  },

  setAudioInputDevice: (deviceId) => {
    get().client?.send({ type: "set_audio_input_device", device_id: deviceId });
  },

  refreshAudioInputDevices: () => {
    get().client?.send({ type: "refresh_audio_input_devices" });
  },

  switchGame: (gameId) => {
    get().client?.send({ type: "switch_game", game_id: gameId });
  },

  createGame: async (id, notes) => {
    const client = get().client;
    if (!client) return;
    await client.upsertGame(id, notes);
    client.send({ type: "switch_game", game_id: id });
  },

  deleteGame: async (id) => {
    const client = get().client;
    if (!client) return;
    await client.deleteGame(id);
  },

  saveProviders: async (payload) => {
    const client = get().client;
    if (!client) return;
    const updated = await client.updateProviders(payload);
    set((prev) =>
      prev.config
        ? { config: { ...prev.config, providers: updated }, lastError: null }
        : prev
    );
  },

  fetchModels: async () => {
    const client = get().client;
    if (!client) return;
    try {
      const models = await client.fetchModels();
      set({ models });
    } catch {
      // Ignore transient network errors
    }
  },

  downloadModel: async (id) => {
    const client = get().client;
    if (!client) return;
    const updated = await client.downloadModel(id);
    set((prev) => ({
      models: prev.models.some((m) => m.id === id)
        ? prev.models.map((m) => (m.id === id ? updated : m))
        : [...prev.models, updated],
    }));
  },

  deleteModel: async (id) => {
    const client = get().client;
    if (!client) return;
    const models = await client.deleteModel(id);
    set({ models });
  },

  fetchVlmModels: async (params) => {
    const client = get().client;
    if (!client) throw new Error("尚未连接服务端");
    return await client.fetchVlmModels(params);
  },
}));
