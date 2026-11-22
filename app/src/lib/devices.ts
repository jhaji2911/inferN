// Equipment: devices a node can sense and act on (a robot vacuum, a room's
// circuits, a machine on a line), each described by its attributes and controls.
import { MESH_URL } from "./mesh";

export type Kind = "number" | "bool" | "text" | "choice" | "action";
export type Permission = "allowed" | "ask" | "blocked";

export type Feed =
  | { kind: "push" }
  | { kind: "simulated" }
  | { kind: "http"; url: string; path?: string; token?: string | null };

export type Target =
  | { kind: "driver" }
  | { kind: "simulated" }
  | { kind: "http"; url: string; method?: string; body?: string; token?: string | null };

export interface Attribute {
  key: string;
  label: string;
  kind: Kind;
  unit: string;
  options: string[];
  measure: string;
  feed: Feed;
  /** The watch this attribute feeds, if any. */
  watch: string | null;
}

export interface Control {
  key: string;
  label: string;
  kind: Kind;
  description: string;
  unit: string;
  options: string[];
  min: number | null;
  max: number | null;
  permission: Permission;
  target: Target;
}

export interface Sample {
  value: unknown;
  ts: number;
  source: string;
}

export interface Device {
  id: string;
  name: string;
  zone: string;
  module: string;
  description: string;
  interval_s: number;
  enabled: boolean;
  created_at: number;
  attributes: Attribute[];
  controls: Control[];
}

export interface DeviceView extends Device {
  values: Record<string, Sample>;
  simulated: boolean;
}

export interface Module {
  id: string;
  name: string;
  category: string;
  description: string;
  device: Device;
}

export type CommandStatus = "pending" | "queued" | "sent" | "done" | "denied" | "failed";

export interface Command {
  id: string;
  device_id: string;
  device_name: string;
  control: string;
  label: string;
  value: unknown;
  by: string;
  at: number;
  status: CommandStatus;
  detail: string;
  decided_by?: string;
}

/** What a paired device shares about each piece of its equipment. */
export interface SummaryItem {
  key: string;
  label: string;
  kind: Kind;
  unit: string;
  value?: unknown;
  ts?: number;
  permission?: Permission;
}

export interface DeviceSummary {
  id: string;
  name: string;
  zone: string;
  module: string;
  enabled: boolean;
  attributes: SummaryItem[];
  controls: SummaryItem[];
}

async function send<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${MESH_URL}/devices${path}`, init);
  const text = await res.text();
  if (!res.ok) throw new Error(text || `HTTP ${res.status}`);
  return JSON.parse(text) as T;
}

const jsonBody = (body: unknown): RequestInit => ({ method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });

export const devices = {
  list: () => send<{ devices: DeviceView[]; commands: Command[] }>(""),
  modules: () => send<{ modules: Module[] }>("/modules"),
  fromModule: (module: string, name?: string, zone?: string) => send<Device>("", jsonBody({ from_module: module, name, zone })),
  /** Register a device from a driver's manifest, or replace one (with id). */
  save: (device: Partial<Device>) => send<Device>("", jsonBody(device)),
  remove: (id: string) => send<{ removed: string }>(`/${encodeURIComponent(id)}`, { method: "DELETE" }),
  values: (id: string, values: Record<string, unknown>, source = "set by hand") => send<{ recorded: number }>(`/${encodeURIComponent(id)}/values`, jsonBody({ values, source })),
  actuate: (id: string, key: string, value: unknown = null, confirmed = false) =>
    send<{ command: Command }>(`/${encodeURIComponent(id)}/controls/${encodeURIComponent(key)}`, jsonBody({ value, confirmed })),
  permission: (id: string, key: string, permission: Permission) =>
    send<{ control: Control }>(`/${encodeURIComponent(id)}/controls/${encodeURIComponent(key)}/permission`, jsonBody({ permission })),
  watch: (id: string, key: string, min: number | null, max: number | null) =>
    send<{ watch: { id: string; name: string } }>(`/${encodeURIComponent(id)}/attributes/${encodeURIComponent(key)}/watch`, jsonBody({ min, max })),
  decide: (commandId: string, approve: boolean) => send<{ command: Command }>(`/commands/${encodeURIComponent(commandId)}/decide`, jsonBody({ approve })),
};

/** A value as a person reads it. */
export function show(value: unknown, unit = ""): string {
  if (value === undefined || value === null) return "–";
  if (value === true) return "On";
  if (value === false) return "Off";
  if (typeof value === "number") return `${Math.round(value * 10) / 10}${unit === "%" ? "%" : unit ? ` ${unit}` : ""}`;
  return String(value);
}
