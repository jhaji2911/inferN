// Webhooks: send what happens here (alerts, readings, new documents) to other
// apps such as n8n, Node-RED, Home Assistant or Zapier.
import { MESH_URL } from "./mesh";

export interface Hook {
  id: string;
  name: string;
  url: string;
  events: string[];
  /** Shown in full only right after the hook is created. */
  secret: string;
  enabled: boolean;
  created_at: number;
}

export interface HookEventKind {
  kind: string;
  about: string;
}

export interface Delivery {
  id: string;
  hook_id: string;
  hook_name: string;
  event: string;
  at: number;
  status: "delivered" | "retrying" | "failed" | string;
  attempts: number;
  code?: number;
  error?: string;
}

async function send<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${MESH_URL}/hooks${path}`, init);
  const text = await res.text();
  if (!res.ok) throw new Error(text || `HTTP ${res.status}`);
  return JSON.parse(text) as T;
}

const post = (body?: unknown): RequestInit => ({
  method: "POST",
  headers: { "Content-Type": "application/json" },
  body: body === undefined ? undefined : JSON.stringify(body),
});

export const hooks = {
  list: () => send<{ hooks: Hook[]; events: HookEventKind[]; waiting: number }>(""),
  save: (hook: Partial<Hook>) => send<Hook>("", post(hook)),
  remove: (id: string) => send<{ removed: boolean }>(`/${encodeURIComponent(id)}`, { method: "DELETE" }),
  test: (id: string) => send<{ delivery: Delivery }>(`/${encodeURIComponent(id)}/test`, post()),
  deliveries: () => send<{ deliveries: Delivery[] }>("/deliveries"),
};

/** The events a new webhook gets unless the person changes them. */
export const DEFAULT_EVENTS = ["alert.raised", "alert.unacknowledged", "alert.acknowledged"];
