// The Aetherion server switch in the desktop app. The app runs the cell, its
// mesh node and (optionally) Ollama in-process; these calls turn it on and off.
import { createContext, createElement, useCallback, useContext, useEffect, useState, type ReactNode } from "react";
import { HAS_TAURI, IS_ANDROID, tauriCall } from "./mesh";
import { play } from "./sound";

export type ServerState = "stopped" | "starting" | "running" | "stopping" | "external" | "error";

export interface ServerSettings {
  autostart: boolean;
  manage_ollama: boolean;
  data_dir?: string | null;
  port: number;
}

export interface ServerStatus {
  state: ServerState;
  error?: string | null;
  urls: string[];
  mesh_port?: number | null;
  node_name?: string | null;
  data_dir: string;
  ollama: "running" | "started" | "not running" | "not installed" | "off";
  since?: number | null;
  settings: ServerSettings;
}

/** Only the desktop app can host the server. */
export const CAN_HOST = HAS_TAURI && !IS_ANDROID;

async function call(command: string, args?: Record<string, unknown>): Promise<ServerStatus> {
  const { value, error } = await tauriCall<ServerStatus>(command, args);
  if (error || !value) throw new Error(error ?? "The server did not answer.");
  return value;
}

export const server = {
  status: () => call("server_status"),
  start: () => call("server_start"),
  stop: () => call("server_stop"),
  save: (settings: ServerSettings) => call("server_settings", { settings }),
};

interface ServerContextValue {
  status: ServerStatus | null;
  busy: boolean;
  error: string | null;
  toggle: (on: boolean) => Promise<void>;
  save: (settings: ServerSettings) => Promise<void>;
  reload: () => Promise<void>;
}

const ServerContext = createContext<ServerContextValue>({
  status: null, busy: false, error: null, toggle: async () => {}, save: async () => {}, reload: async () => {},
});

export function ServerProvider({ children, onChange }: { children: ReactNode; onChange?: () => void }) {
  const [status, setStatus] = useState<ServerStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const reload = useCallback(async () => {
    if (!CAN_HOST) return;
    try {
      setStatus(await server.status());
    } catch {
      // Not running inside the desktop app.
    }
  }, []);

  useEffect(() => {
    void reload();
    // Starting can take a while (Ollama loading); poll faster until it settles.
    const fast = status?.state === "starting" || status?.state === "stopping";
    const timer = setInterval(() => void reload(), fast ? 1000 : 8000);
    return () => clearInterval(timer);
  }, [reload, status?.state]);

  const toggle = useCallback(async (on: boolean) => {
    setBusy(true);
    setError(null);
    setStatus((current) => (current ? { ...current, state: on ? "starting" : "stopping" } : current));
    try {
      const next = await (on ? server.start() : server.stop());
      setStatus(next);
      if (on ? next.state === "running" : next.state === "stopped") play(on ? "power-on" : "power-off");
      onChange?.();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
      await reload();
    } finally {
      setBusy(false);
    }
  }, [onChange, reload]);

  const save = useCallback(async (settings: ServerSettings) => {
    setError(null);
    try {
      setStatus(await server.save(settings));
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    }
  }, []);

  return createElement(ServerContext.Provider, { value: { status, busy, error, toggle, save, reload } }, children);
}

export function useServer(): ServerContextValue {
  return useContext(ServerContext);
}
