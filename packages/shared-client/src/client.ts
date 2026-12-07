import type {
  GameProfile,
  LocalModelInfo,
  ProvidersUpdatePayload,
  RedactedAppConfig,
  RedactedProvidersConfig,
  UiCommand,
  UiEvent,
} from "./types";

export class CompanionClient {
  private ws: WebSocket | null = null;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private manualClose = false;
  private readonly baseHttpUrl: string;
  private readonly wsUrl: string;

  constructor(serverOrigin: string) {
    const clean = serverOrigin.replace(/\/+$/, "");
    this.baseHttpUrl = clean;
    this.wsUrl = clean.replace(/^http/, "ws") + "/ws/ui";
  }

  connect(
    onEvent: (event: UiEvent) => void,
    onStatusChange: (connected: boolean) => void
  ): void {
    this.manualClose = false;
    this.openSocket(onEvent, onStatusChange);
  }

  private openSocket(
    onEvent: (event: UiEvent) => void,
    onStatusChange: (connected: boolean) => void
  ): void {
    if (this.ws) {
      this.ws.close();
      this.ws = null;
    }

    const ws = new WebSocket(this.wsUrl);
    this.ws = ws;

    ws.onopen = () => onStatusChange(true);

    ws.onmessage = (evt) => {
      try {
        const parsed = JSON.parse(String(evt.data)) as UiEvent;
        onEvent(parsed);
      } catch {
        // Ignore malformed payloads
      }
    };

    ws.onclose = () => {
      onStatusChange(false);
      if (!this.manualClose) {
        this.reconnectTimer = setTimeout(
          () => this.openSocket(onEvent, onStatusChange),
          2000
        );
      }
    };

    ws.onerror = () => {
      ws.close();
    };
  }

  disconnect(): void {
    this.manualClose = true;
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    this.ws?.close();
    this.ws = null;
  }

  send(command: UiCommand): void {
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(command));
    }
  }

  async fetchConfig(): Promise<RedactedAppConfig> {
    const res = await fetch(`${this.baseHttpUrl}/api/config`);
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    return (await res.json()) as RedactedAppConfig;
  }

  async updateProviders(
    providers: ProvidersUpdatePayload
  ): Promise<RedactedProvidersConfig> {
    const res = await fetch(`${this.baseHttpUrl}/api/config/providers`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(providers),
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    return (await res.json()) as RedactedProvidersConfig;
  }

  async upsertGame(
    id: string,
    notes?: string
  ): Promise<GameProfile> {
    const res = await fetch(`${this.baseHttpUrl}/api/games`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ id, notes: notes ?? "" }),
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    return (await res.json()) as GameProfile;
  }

  async deleteGame(id: string): Promise<void> {
    const res = await fetch(
      `${this.baseHttpUrl}/api/games/${encodeURIComponent(id)}`,
      { method: "DELETE" }
    );
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
  }

  async fetchModels(): Promise<LocalModelInfo[]> {
    const res = await fetch(`${this.baseHttpUrl}/api/models`);
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    return (await res.json()) as LocalModelInfo[];
  }

  async downloadModel(id: string): Promise<LocalModelInfo> {
    const res = await fetch(
      `${this.baseHttpUrl}/api/models/${encodeURIComponent(id)}/download`,
      { method: "POST" }
    );
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    return (await res.json()) as LocalModelInfo;
  }

  async deleteModel(id: string): Promise<LocalModelInfo[]> {
    const res = await fetch(
      `${this.baseHttpUrl}/api/models/${encodeURIComponent(id)}`,
      { method: "DELETE" }
    );
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    return (await res.json()) as LocalModelInfo[];
  }

  async fetchVlmModels(params: {
    adapter?: string | null;
    base_url?: string | null;
    api_key?: string | null;
  }): Promise<string[]> {
    const res = await fetch(`${this.baseHttpUrl}/api/vlm/models`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(params),
    });
    const data = (await res.json().catch(() => ({}))) as {
      models?: string[];
      error?: string;
    };
    if (!res.ok) {
      throw new Error(data.error || `HTTP ${res.status}`);
    }
    return data.models ?? [];
  }
}
