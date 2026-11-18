// Watches: something a device keeps an eye on (a fridge display through the
// camera, or values a sensor posts), and the alerts they raise.
import { MESH_URL } from "./mesh";

export type WatchStatus = "normal" | "watching" | "alert" | "unknown";

export interface Watch {
  id: string;
  name: string;
  zone: string;
  kind: string;
  product: string;
  min: number | null;
  max: number | null;
  sustain_minutes: number;
  interval_s: number;
  workflow: string | null;
  enabled: boolean;
  created_at: number;
}

export interface Reading {
  ts: number;
  value: number | null;
  confidence: number;
  source: string;
  raw?: string;
}

/** One level of the decision ladder: 0 sense, 1 rules, 2 local model, 3 escalate, 4 people. */
export interface LadderStep {
  level: number;
  name: string;
  outcome: string;
  detail: string;
  by?: string;
  took_ms: number;
}

export interface Assessment {
  ts: number;
  value: number | null;
  status: WatchStatus;
  steps: LadderStep[];
  alert_id?: string;
}

export interface WatchView extends Watch {
  latest: Reading | null;
  assessment: Assessment | null;
  series: [number, number][];
}

/** What a paired device shares about each of its watches. */
export interface WatchSummary {
  id: string;
  name: string;
  zone: string;
  min: number | null;
  max: number | null;
  enabled: boolean;
  status: WatchStatus | null;
  value: number | null;
  ts: number | null;
  source: string | null;
  series: [number, number][];
}

export interface WatchAlert {
  id: string;
  watch_id: string;
  watch_name: string;
  zone: string;
  origin_node: string;
  origin_name: string;
  severity: "critical" | "warning" | "info" | string;
  title: string;
  detail: string;
  actions: string[];
  created_at: number;
  updated_at: number;
  acked_by?: string;
  acked_at?: number;
}

async function send<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${MESH_URL}/watches${path}`, init);
  const text = await res.text();
  if (!res.ok) throw new Error(text || `HTTP ${res.status}`);
  return JSON.parse(text) as T;
}

const jsonBody = (body: unknown): RequestInit => ({ method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });

export const watches = {
  list: () => send<{ watches: WatchView[]; alerts: WatchAlert[] }>(""),
  save: (watch: Partial<Watch>) => {
    const { id, name, zone, kind, product, min, max, sustain_minutes, interval_s, workflow, enabled } = watch;
    return send<Watch>("", jsonBody({ id, name, zone, kind, product, min, max, sustain_minutes, interval_s, workflow, enabled }));
  },
  remove: (id: string) => send<{ removed: boolean }>(`/${encodeURIComponent(id)}`, { method: "DELETE" }),
  reading: (id: string, value: number, source = "manual") => send<{ assessment: Assessment }>(`/${encodeURIComponent(id)}/reading`, jsonBody({ value, source })),
  frame: (id: string, image: Blob) =>
    send<{ assessment: Assessment }>(`/${encodeURIComponent(id)}/frame`, { method: "POST", headers: { "Content-Type": image.type || "image/jpeg" }, body: image }),
  ack: (alertId: string) => send<{ alert: WatchAlert }>(`/alerts/${encodeURIComponent(alertId)}/ack`, { method: "POST" }),
};
