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
  /** "structured": it produces schema-valid JSON, declared or proven by a check. */
  features?: string[];
}

/** The result of asking a model to do a small, checkable job. */
export interface ProviderCheck {
  provider_id: string;
  model: string;
  structured: boolean;
  attempts: number;
  ms: number;
  detail: string;
  at: number;
  definitive: boolean;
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
  /** Text recognition engine this peer offers, if any. */
  ocr?: string | null;
  /** Vision model this peer can run on photos, if any. */
  vision?: string | null;
  /** What this peer is watching, as of its last check-in. */
  watches?: import("./watches").WatchSummary[];
  /** The equipment this peer can sense and act on, as of its last check-in. */
  devices?: import("./devices").DeviceSummary[];
  /** Whether this peer's source library matches ours; null until known. */
  knowledge_synced?: boolean | null;
}

export interface LibraryStats {
  sources: number;
  chunks: number;
  characters: number;
  digest: string;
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
  /** Text recognition engine on this device, if any. */
  ocr?: string | null;
  /** Vision model on this device, if any. */
  vision?: string | null;
  checks?: ProviderCheck[];
}

/** A device that tapped this one and is waiting for the code shown here. */
export interface PairRequest {
  node_id: string;
  name: string;
  ts: number;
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
  knowledge?: LibraryStats;
  pair_requests?: PairRequest[];
  /** Open alerts from watches, and ones acknowledged in the last ten minutes. */
  alerts?: import("./watches").WatchAlert[];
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
  /** Hybrid-reasoning models think only when this is explicitly true. */
  reasoning?: boolean;
  /** Ground the answer in the node's source library (default true). */
  retrieve?: boolean;
  /** What to search the library for, when the prompt carries a conversation. */
  query?: string;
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

export interface RouteStep {
  node_name: string;
  provider: string;
  outcome: string;
}

export interface InferOutcome {
  text: string;
  served_by: ServedBy;
  latency_ms: number;
  route: { node_name: string; provider: string; outcome: string }[];
  /** How well the answer is grounded in the sources; absent when the library was off. */
  confidence?: Confidence;
}

export interface Confidence {
  level: "high" | "medium" | "low" | "none";
  score: number;
  /** Best source's match to the question. */
  evidence: number;
  /** Share of the answer's statements found in the sources. */
  support: number;
  /** Separate documents that matched well. */
  sources: number;
  reason: string;
}

export interface InferFailure {
  message: string;
  route: { node_name: string; provider: string; outcome: string }[];
  rejected: { who: string; reason: string }[];
}

export type InferUpdate =
  | { type: "started"; request_id: string }
  | { type: "context"; items: ContextItem[] }
  | { type: "candidates"; count: number }
  | { type: "attempt"; node_name: string; provider: string }
  | { type: "token"; delta: string }
  | { type: "done"; outcome: InferOutcome }
  | { type: "failed"; failure: InferFailure };

export interface MeshEventHandlers {
  onSnapshot?: (snapshot: Snapshot) => void;
  onChange?: () => void;
  onError?: (message: string) => void;
}

const BASE =
  (import.meta.env?.VITE_CELL_URL as string | undefined) ?? "http://localhost:8080";

/** True inside the Tauri app, where Bluetooth and other device features exist. */
export const HAS_TAURI = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** The phone hosts its own mesh node; the desktop's cell nests mesh control. */
export const IS_ANDROID =
  typeof navigator !== "undefined" && /Android/i.test(navigator.userAgent);

const MESH_BASE = IS_ANDROID ? "http://127.0.0.1:7777" : BASE;
const MESH_PREFIX = IS_ANDROID ? "" : "/mesh";

/** Root of this device's mesh control API (its own node, on every platform). */
export const MESH_URL = `${MESH_BASE}${MESH_PREFIX}`;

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

/** Parse one SSE frame. Keepalive frames have no data and are ignored. */
function parseEventBlock(block: string): { event: string; data: string } | null {
  let event = "message";
  let data = "";
  for (const line of block.split("\n")) {
    if (line.startsWith("event:")) event = line.slice(6).trim();
    if (line.startsWith("data:")) data += line.slice(5).replace(/^ /, "");
  }
  return data ? { event, data } : null;
}

/**
 * POST + SSE: EventSource cannot send a JSON body, so inference streams use
 * fetch and a streaming reader. Each update arrives as soon as the router has
 * a candidate or the local model produces another token.
 */
async function streamUpdates(request: InferRequest, onUpdate: (update: InferUpdate) => void, signal?: AbortSignal): Promise<void> {
  const response = await fetch(`${MESH_BASE}${MESH_PREFIX}/infer/stream`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(request),
    signal,
  });
  if (!response.ok) {
    const detail = await response.text().catch(() => "");
    throw new Error(detail || `mesh /infer/stream: ${response.status}`);
  }
  const reader = response.body?.getReader();
  if (!reader) throw new Error("this browser cannot read inference streams");
  const decoder = new TextDecoder();
  let buffer = "";
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true }).replace(/\r\n/g, "\n");
      let boundary = buffer.indexOf("\n\n");
      while (boundary >= 0) {
        const frame = parseEventBlock(buffer.slice(0, boundary));
        if (frame?.event === "update") {
          onUpdate(JSON.parse(frame.data) as InferUpdate);
        }
        buffer = buffer.slice(boundary + 2);
        boundary = buffer.indexOf("\n\n");
      }
    }
  } finally {
    reader.releaseLock();
  }
}

/** Subscribe to mesh state changes. Returns an unsubscribe function. */
function subscribeEvents(handlers: MeshEventHandlers): () => void {
  const source = new EventSource(`${MESH_BASE}${MESH_PREFIX}/events`);
  source.addEventListener("snapshot", (event) => {
    try {
      handlers.onSnapshot?.(JSON.parse((event as MessageEvent).data) as Snapshot);
    } catch {
      handlers.onError?.("Could not read the mesh snapshot");
    }
  });
  source.addEventListener("change", () => handlers.onChange?.());
  source.onerror = () => handlers.onError?.("Live connection lost; retrying");
  return () => source.close();
}

export const mesh = {
  state: (): Promise<Snapshot> => json("/state"),
  pairingOpen: (): Promise<PairingView> => json("/pairing/open", { method: "POST" }),
  pairingClose: (): Promise<{ status: string }> => json("/pairing/close", { method: "POST" }),
  pair: (addrs: string[], code: string): Promise<{ status: string; node_id: string; name: string }> =>
    json("/pairing", { method: "POST", body: JSON.stringify({ addrs, code }) }),
  /** Tap-to-connect: ask a nearby device to show its pairing code. */
  requestPairing: (addrs: string[]): Promise<{ status: string; name: string; node_id: string }> =>
    json("/pairing/request", { method: "POST", body: JSON.stringify({ addrs }) }),
  /** Ask each local model to do the probe job again. */
  verify: (): Promise<{ checks: ProviderCheck[]; providers: ProviderInfo[] }> =>
    json("/providers/verify", { method: "POST" }),
  forget: (node_id: string): Promise<{ removed: boolean }> =>
    json("/pairing/forget", { method: "POST", body: JSON.stringify({ node_id }) }),
  /** A paired device is reachable at new addresses (its offline hotspot). */
  peerAddrs: (node_id: string, addrs: string[]): Promise<{ online: boolean }> =>
    json("/peers/addrs", { method: "POST", body: JSON.stringify({ node_id, addrs }) }),
  infer: (request: InferRequest): Promise<InferOutcome> =>
    json("/infer", { method: "POST", body: JSON.stringify(request) }),
  inferStream: streamUpdates,
  events: subscribeEvents,
};

export interface Host {
  node: string;
  model: string;
  remote: boolean;
}

/**
 * Where a job that needs checked JSON (document analysis, workflows) will run:
 * the most capable model, on this device or a connected one, that has shown it
 * can produce schema-valid output. Null when none has.
 */
export function capableHost(snapshot: Snapshot): Host | null {
  const options: (Host & { tier: number })[] = [];
  const consider = (providers: ProviderInfo[], node: string, remote: boolean) => {
    for (const p of providers) {
      if (p.ready && p.locality === "on_device" && p.features?.includes("structured")) {
        options.push({ node, model: p.models[0] ?? p.label, remote, tier: p.tier });
      }
    }
  };
  consider(snapshot.me.providers, snapshot.me.name, false);
  for (const peer of snapshot.peers.filter((p) => p.online)) consider(peer.providers, peer.name, true);
  options.sort((a, b) => b.tier - a.tier || Number(a.remote) - Number(b.remote));
  return options[0] ?? null;
}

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
