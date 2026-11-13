// Client for the Aetherion cell server (the Rust `aetherion-server`).

export type DeviceStatus = "Active" | "Revoked";

export interface Device {
  device_id: string;
  public_key: string;
  zones: string[];
  kinds: string[];
  status: DeviceStatus;
}

export interface AuditEntry {
  timestamp_unix_ms: number;
  event_id: string;
  stage: string;
  message: string;
}

export type DecisionKind =
  | { Recommend: string }
  | "Escalate"
  | "Abstain"
  | "Reject";

export interface Decision {
  kind: DecisionKind;
  summary: string;
  confidence: number;
  citations: string[];
  model: string;
}

export interface InferenceContext {
  title: string;
  body: string;
  score: number;
}

export interface InferenceResponse {
  provider: "opencode";
  text: string;
}

const DEFAULT_URL =
  (import.meta.env?.VITE_CELL_URL as string | undefined) ?? "http://localhost:8080";

export class CellClient {
  constructor(private baseUrl: string = DEFAULT_URL) {}

  private async json<T>(path: string, init?: RequestInit): Promise<T> {
    const res = await fetch(`${this.baseUrl}${path}`, {
      headers: { "Content-Type": "application/json" },
      ...init,
    });
    if (!res.ok) {
      const detail = await res.text().catch(() => "");
      throw new Error(detail || `cell ${path}: ${res.status}`);
    }
    return res.json() as Promise<T>;
  }

  health(): Promise<{ status: string }> {
    return this.json("/health");
  }

  inferenceHealth(): Promise<{ provider: string; available: boolean; program?: string }> {
    return this.json("/inference/health");
  }

  infer(prompt: string, context: InferenceContext[] = []): Promise<InferenceResponse> {
    return this.json("/inference", {
      method: "POST",
      body: JSON.stringify({ prompt, context }),
    });
  }

  devices(): Promise<Device[]> {
    return this.json("/devices");
  }

  async audit(): Promise<AuditEntry[]> {
    const res = await fetch(`${this.baseUrl}/audit`);
    if (!res.ok) throw new Error(`cell /audit: ${res.status}`);
    const text = await res.text();
    return text
      .split("\n")
      .map((l) => l.trim())
      .filter(Boolean)
      .map((l) => JSON.parse(l) as AuditEntry);
  }

  enroll(device: Device): Promise<{ status: string }> {
    return this.json("/enroll", { method: "POST", body: JSON.stringify(device) });
  }

  revoke(device_id: string): Promise<{ status: string }> {
    return this.json("/revoke", { method: "POST", body: JSON.stringify({ device_id }) });
  }
}
