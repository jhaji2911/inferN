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
