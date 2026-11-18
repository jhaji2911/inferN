// Client for deterministic workflows. The same inputs always produce the same
// output: severities and categories come from rules, model text is generated
// greedily against a schema, and finished runs are recorded and replayed.
import { MESH_URL } from "./mesh";

export type FieldKind = "string" | "number" | "integer" | "boolean" | "enum";

export interface WorkflowField {
  name: string;
  label: string;
  type: FieldKind;
  required: boolean;
  options: string[];
  min?: number | null;
  max?: number | null;
  default?: unknown;
  help: string;
  multiline: boolean;
  max_length?: number | null;
}

export interface WorkflowStep {
  id: string;
  kind: "rules" | "retrieve" | "llm";
}

export interface Workflow {
  id: string;
  name: string;
  description: string;
  version: number;
  inputs: WorkflowField[];
  steps: WorkflowStep[];
  output: Record<string, unknown>;
  privacy: "device" | "mesh" | "cloud";
  builtin: boolean;
}

export interface StepTrace {
  id: string;
  kind: string;
  skipped: boolean;
  output: unknown;
  ms: number;
  note?: string | null;
}

export interface WorkflowRun {
  workflow: string;
  version: number;
  inputs: Record<string, unknown>;
  output: Record<string, unknown>;
  trace: StepTrace[];
  digest: string;
  output_hash: string;
  cached: boolean;
  ran_at: number;
  took_ms: number;
}

const BASE = `${MESH_URL}/workflows`;

async function call<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(`${BASE}${path}`, { headers: { "Content-Type": "application/json" }, ...init });
  if (!response.ok) throw new Error((await response.text().catch(() => "")) || `request failed (${response.status})`);
  return response.json() as Promise<T>;
}

export const workflows = {
  list: async (): Promise<Workflow[]> => (await call<{ workflows: Workflow[] }>("")).workflows,
  run: (id: string, inputs: Record<string, unknown>, fresh = false): Promise<WorkflowRun> =>
    call(`/${encodeURIComponent(id)}/run`, { method: "POST", body: JSON.stringify({ inputs, fresh }) }),
  save: (workflow: unknown & { id: string }): Promise<Workflow> =>
    call(`/${encodeURIComponent(workflow.id)}`, { method: "PUT", body: JSON.stringify(workflow) }),
  remove: (id: string): Promise<{ removed: boolean }> => call(`/${encodeURIComponent(id)}`, { method: "DELETE" }),
  get: (id: string): Promise<Workflow> => call(`/${encodeURIComponent(id)}`),
};
