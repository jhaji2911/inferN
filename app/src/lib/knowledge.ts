// Client for this device's replica of the shared source library. Each node
// (desktop cell, phone) serves the same API and replicates to paired devices.
import { MESH_URL, type ContextItem, type LibraryStats } from "./mesh";

export interface Abstraction {
  summary: string;
  topics: string[];
  terms: { term: string; definition: string }[];
  questions: string[];
  model: string;
  generated_at: number;
}

export interface AnalysisStatus {
  running: boolean;
  done: number;
  total: number;
  failed: number;
  last_error?: string | null;
}

export interface DomainMap {
  analysed: number;
  pending: number;
  topics: { topic: string; sources: string[] }[];
  glossary: { term: string; definition: string; source: string }[];
}

export interface StarterPack {
  id: string;
  name: string;
  description: string;
  documents: number;
  installed: number;
}

export interface KnowledgeSource {
  id: string;
  title: string;
  kind: "file" | "url" | "note" | string;
  origin: string;
  author: string;
  characters: number;
  chunks: number;
  created_at: number;
  updated_at: number;
  abstraction?: Abstraction | null;
}

export interface Replica {
  node_id: string;
  name: string;
  online: boolean;
  in_sync: boolean | null;
}

export interface Library {
  sources: KnowledgeSource[];
  stats: LibraryStats;
  replicas: Replica[];
  analysis: AnalysisStatus;
}

export interface UploadResult {
  file: string;
  source?: KnowledgeSource;
  error?: string;
}

const BASE = `${MESH_URL}/knowledge`;

async function call<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(`${BASE}${path}`, {
    ...init,
    headers: init?.body instanceof FormData ? undefined : { "Content-Type": "application/json" },
  });
  if (!response.ok) {
    const detail = await response.text().catch(() => "");
    throw new Error(detail || `library request failed (${response.status})`);
  }
  return response.json() as Promise<T>;
}

/** A limit a document states, checked against its own sentence. */
export interface Limit {
  subject: string;
  kind: "temperature" | "humidity" | string;
  min: number | null;
  max: number | null;
  basis: import("./watches").Basis;
}

export const knowledge = {
  list: (): Promise<Library> => call(""),
  search: (query: string, limit = 5): Promise<{ results: ContextItem[] }> =>
    call("/search", { method: "POST", body: JSON.stringify({ query, limit }) }),
  addNote: (title: string, body: string): Promise<{ source: KnowledgeSource }> =>
    call("/note", { method: "POST", body: JSON.stringify({ title, body }) }),
  addUrl: (url: string): Promise<{ source: KnowledgeSource }> =>
    call("/url", { method: "POST", body: JSON.stringify({ url }) }),
  /**
   * One file per request, so each file reports its own progress and error.
   * With `describe`, a photo is also described by a vision model, here or on a
   * connected device.
   */
  async addFile(file: File, describe = false): Promise<UploadResult> {
    const form = new FormData();
    const photo = file.type.startsWith("image/");
    // A folder pick carries the relative path; keep it as the source origin.
    form.append("file", photo ? await shrinkPhoto(file) : file, file.webkitRelativePath || file.name);
    const { results } = await call<{ results: UploadResult[] }>(`/upload${describe && photo ? "?describe=true" : ""}`, { method: "POST", body: form });
    return results[0];
  },
  body: (id: string): Promise<{ body: string }> => call(`/${encodeURIComponent(id)}`),
  remove: (id: string): Promise<{ removed: boolean }> => call(`/${encodeURIComponent(id)}`, { method: "DELETE" }),
  limits: (id: string): Promise<{ limits: Limit[] }> => call(`/${encodeURIComponent(id)}/limits`, { method: "POST" }),
  sync: (): Promise<{ pulled: number }> => call("/sync", { method: "POST" }),
  domains: (): Promise<{ domains: DomainMap; analysis: AnalysisStatus }> => call("/domains"),
  analyse: (redo = false): Promise<{ queued: number; analysis: AnalysisStatus }> =>
    call("/analyse", { method: "POST", body: JSON.stringify({ redo }) }),
  packs: (): Promise<{ packs: StarterPack[] }> => call("/seed"),
  seed: (pack: string): Promise<{ installed: number; analysing: number }> =>
    call("/seed", { method: "POST", body: JSON.stringify({ pack }) }),
};

export function kindLabel(kind: string): string {
  return kind === "file" ? "File" : kind === "photo" ? "Photo" : kind === "url" ? "Web" : "Note";
}

/** Camera photos are 3-5 MB at 4000 px; 2048 px is plenty to read and to describe. */
async function shrinkPhoto(file: File): Promise<File> {
  if (file.size < 1_500_000 || !/^image\/(jpeg|png|webp)$/.test(file.type)) return file;
  try {
    const bitmap = await createImageBitmap(file);
    const scale = Math.min(1, 2048 / Math.max(bitmap.width, bitmap.height));
    if (scale === 1 && file.size < 3_000_000) return file;
    const canvas = document.createElement("canvas");
    canvas.width = Math.round(bitmap.width * scale);
    canvas.height = Math.round(bitmap.height * scale);
    canvas.getContext("2d")?.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/jpeg", 0.88));
    return blob ? new File([blob], file.name.replace(/\.\w+$/, ".jpg"), { type: "image/jpeg" }) : file;
  } catch {
    return file;
  }
}

export function formatSize(characters: number): string {
  if (characters < 1_000) return `${characters} chars`;
  if (characters < 1_000_000) return `${(characters / 1_000).toFixed(characters < 10_000 ? 1 : 0)}k chars`;
  return `${(characters / 1_000_000).toFixed(1)}M chars`;
}

export function timeAgo(ms: number, now = Date.now()): string {
  const seconds = Math.max(0, Math.round((now - ms) / 1000));
  if (seconds < 45) return "just now";
  if (seconds < 3600) return `${Math.round(seconds / 60)} min ago`;
  if (seconds < 86_400) return `${Math.round(seconds / 3600)} h ago`;
  return new Date(ms).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}
