// Client for the Aetherion mesh control API (served under `/mesh` by the cell).

export type Locality = "on_device" | "cloud";
export type Privacy = "device" | "mesh" | "cloud";
export type Strategy = "local_first" | "most_capable" | { specific: string };

export interface ProviderInfo {
  id: string;
  kind: string;
  label: string;
  models: string[];
  locality: Locality;
  tier: number;
  ready: boolean;
  detail: string;
  max_context_tokens?: number;
  constraints: string[];
}

export interface NearbyView {
  node_id: string;
  name: string;
  platform: string;
  addrs: string[];
  first_seen: number;
  last_seen: number;
  verified: boolean;
  trusted: boolean;
}

export interface PeerView {
  node_id: string;
  name: string;
  online: boolean;
  rtt_ms?: number;
  failures: number;
  last_error?: string;
  addrs: string[];
  providers: ProviderInfo[];
  paired_at: number;
}

export interface PairingView {
  code: string;
  expires_in_s: number;
  attempts_left: number;
}

export interface SelfView {
  node_id: string;
  name: string;
  platform: string;
  port: number;
  addrs: string[];
  providers: ProviderInfo[];
  pairing?: PairingView;
  discovery: string;
}

export interface MeshEvent {
  ts: number;
  kind: string;
  message: string;
}

export interface Snapshot {
  me: SelfView;
  nearby: NearbyView[];
  peers: PeerView[];
  events: MeshEvent[];
}

export interface ContextItem {
  title: string;
  body: string;
  score: number;
}

export interface InferRequest {
  prompt: string;
  context?: ContextItem[];
  model?: string;
  max_output_tokens?: number;
  privacy?: Privacy;
  strategy?: Strategy;
}

export interface ServedBy {
  node_id: string;
  node_name: string;
  provider_id: string;
  provider_label: string;
  model: string;
  locality: Locality;
  remote: boolean;
}

export interface InferOutcome {
  text: string;
  served_by: ServedBy;
  latency_ms: number;
  route: { node_name: string; provider: string; outcome: string }[];
}

export interface InferFailure {
  message: string;
  route: { node_name: string; provider: string; outcome: string }[];
  rejected: { who: string; reason: string }[];
}

const BASE =
  (import.meta.env?.VITE_CELL_URL as string | undefined) ?? "http://localhost:8080";

/** The phone hosts its own mesh node; the desktop's cell nests mesh control. */
export const IS_ANDROID =
  typeof navigator !== "undefined" && /Android/i.test(navigator.userAgent);

const MESH_BASE = IS_ANDROID ? "http://127.0.0.1:7777" : BASE;
const MESH_PREFIX = IS_ANDROID ? "" : "/mesh";

async function json<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${MESH_BASE}${MESH_PREFIX}${path}`, {
    headers: { "Content-Type": "application/json" },
    ...init,
  });
  if (!res.ok) {
    const detail = await res.text().catch(() => "");
    throw new Error(detail || `mesh ${path}: ${res.status}`);
  }
  return res.json() as Promise<T>;
}

export const mesh = {
  state: (): Promise<Snapshot> => json("/state"),
  pairingOpen: (): Promise<PairingView> => json("/pairing/open", { method: "POST" }),
  pairingClose: (): Promise<{ status: string }> => json("/pairing/close", { method: "POST" }),
  pair: (addrs: string[], code: string): Promise<{ status: string; node_id: string; name: string }> =>
    json("/pairing", { method: "POST", body: JSON.stringify({ addrs, code }) }),
  forget: (node_id: string): Promise<{ removed: boolean }> =>
    json("/pairing/forget", { method: "POST", body: JSON.stringify({ node_id }) }),
  infer: (request: InferRequest): Promise<InferOutcome> =>
    json("/infer", { method: "POST", body: JSON.stringify(request) }),
};

/** Invoke a Tauri command, or return null outside Tauri (browser). */
export async function tauriInvoke<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T | null> {
  const { value } = await tauriCall<T>(cmd, args);
  return value;
}

/** Invoke a Tauri command, keeping the failure message so the UI can show it. */
export async function tauriCall<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<{ value: T | null; error: string | null }> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return { value: await invoke<T>(cmd, args), error: null };
  } catch (e) {
    return { value: null, error: e instanceof Error ? e.message : String(e) };
  }
}

/**
 * Ask Android for the Bluetooth permissions the pairing radio needs. Returns a
 * description of the problem, or null when the request went through.
 */
export async function requestBlePermissions(): Promise<string | null> {
  try {
    const { requestPermissions } = await import("@tauri-apps/api/core");
    const pending = requestPermissions("device") as Promise<Record<string, string>>;
    // Never let a stuck platform prompt block the button.
    const states = await Promise.race([
      pending,
      new Promise<Record<string, string>>((_, reject) =>
        setTimeout(() => reject(new Error("permission request timed out")), 2500),
      ),
    ]);
    const denied = Object.entries(states ?? {}).find(([, state]) => state !== "granted");
    return denied ? `Bluetooth permission is ${denied[1]}` : null;
  } catch {
    // The native side requests it itself and reports a clear error if refused.
    return null;
  }
}
