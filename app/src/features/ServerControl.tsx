import { useEffect, useState } from "react";
import { CAN_HOST, useServer, type ServerStatus } from "../lib/server";
import { Badge, Button, Input, Stack, Switch, Text } from "../design/components";
import { Icon } from "../design/icons";
import { Sheet } from "../design/Sheet";

const LABEL: Record<ServerStatus["state"], string> = {
  stopped: "Server off",
  starting: "Starting…",
  running: "Server on",
  stopping: "Stopping…",
  external: "Server on",
  error: "Server off",
};

const OLLAMA: Record<ServerStatus["ollama"], string> = {
  running: "Ollama is running. It stops when you switch the server off.",
  started: "Ollama was started with the server and stops with it, models included.",
  "not running": "Ollama is installed but not running.",
  "not installed": "Ollama is not installed, so this Mac has no local model. Paired devices can still answer.",
  off: "Ollama is not managed by the app, so it keeps running when the server is off.",
};

function since(ms?: number | null): string {
  if (!ms) return "";
  const minutes = Math.round((Date.now() - ms) / 60000);
  return minutes < 1 ? "just now" : minutes < 60 ? `${minutes} min` : `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

function ServerSheet({ onClose }: { onClose: () => void }) {
  const { status, busy, error, toggle, save } = useServer();
  const [dataDir, setDataDir] = useState(status?.settings.data_dir ?? "");
  const [port, setPort] = useState(String(status?.settings.port ?? 8080));
  const [copied, setCopied] = useState<string | null>(null);
  useEffect(() => {
    setDataDir(status?.settings.data_dir ?? "");
    setPort(String(status?.settings.port ?? 8080));
  }, [status?.settings.data_dir, status?.settings.port]);

  if (!status) return null;
  const on = status.state === "running" || status.state === "starting";
  const external = status.state === "external";
  const locked = on || status.state === "stopping";
  const settingsChanged = (dataDir || null) !== (status.settings.data_dir || null) || Number(port) !== status.settings.port;

  return (
    <Sheet title="inferN server" onClose={onClose}>
      <Switch
        checked={on || external}
        disabled={busy || external || status.state === "stopping"}
        onChange={(next) => void toggle(next)}
        label={status.state === "starting" ? "Starting…" : status.state === "stopping" ? "Stopping…" : on ? "On" : external ? "On (started outside this app)" : "Off"}
        description={on
          ? "This Mac serves its models, library and workflows to every paired device."
          : external
            ? "Another inferN server already owns this port, probably started from a terminal. Stop it there to control it here."
            : "Turn on to serve this Mac's models, library and workflows to your devices."}
      />

      {(error || status.error) && <div className={`callout ${status.state === "running" ? "callout-warning" : "callout-error"}`} role="alert">{error ?? status.error}</div>}

      {status.state === "running" && (
        <div className="kv">
          <span>Reachable at</span>
          <span className="stack" style={{ gap: 4 }}>
            {status.urls.map((url) => (
              <span key={url} className="row" style={{ gap: 6 }}>
                <span className="t-mono">{url}</span>
                <button className="icon-btn" aria-label={`Copy ${url}`}
                  onClick={() => void navigator.clipboard?.writeText(url).then(() => { setCopied(url); setTimeout(() => setCopied(null), 1400); }).catch(() => {})}>
                  <Icon name={copied === url ? "check" : "copy"} small />
                </button>
              </span>
            ))}
            {status.urls.length === 0 && <span className="t-muted">this Mac only (no network address)</span>}
          </span>
          <span>Mesh</span><span>{status.node_name} · peer port {status.mesh_port}</span>
          <span>Models</span><span>{OLLAMA[status.ollama]}</span>
          <span>Running for</span><span>{since(status.since)}</span>
        </div>
      )}
      {status.state !== "running" && <Text size="small" muted>{OLLAMA[status.ollama]}</Text>}

      <Stack gap="var(--space-2)">
        <span className="section-label">Settings</span>
        <Switch checked={status.settings.autostart} onChange={(next) => void save({ ...status.settings, autostart: next })}
          label="Start when inferN opens" description="Turn the server on every time the app starts." />
        <Switch checked={status.settings.manage_ollama} onChange={(next) => void save({ ...status.settings, manage_ollama: next })}
          label="Start Ollama with the server" description="Start Ollama with the server if it isn't running, and stop it with the server even if something else started it, so no model stays in memory. Nothing is downloaded." />
        <div className="field">
          <label htmlFor="server-data">Data folder</label>
          <Input id="server-data" value={dataDir} disabled={locked} placeholder={status.data_dir}
            onChange={(event) => setDataDir(event.target.value)} />
          <span className="t-small t-faint">Identity, pairings, library and audit trail. {locked ? "Switch the server off to change it." : "Leave empty for the default."}</span>
        </div>
        <div className="row wrap" style={{ gap: "var(--space-2)", alignItems: "flex-end" }}>
          <div className="field" style={{ width: 120 }}>
            <label htmlFor="server-port">Port</label>
            <Input id="server-port" inputMode="numeric" value={port} disabled={locked} onChange={(event) => setPort(event.target.value.replace(/\D/g, ""))} />
          </div>
          {settingsChanged && !locked && (
            <Button variant="secondary" onClick={() => void save({ ...status.settings, data_dir: dataDir.trim() || null, port: Number(port) || 8080 })}>Save</Button>
          )}
        </div>
        {Number(port) !== 8080 && <Text size="small" muted>The app's own screens expect port 8080; other ports suit a second server for testing.</Text>}
      </Stack>
    </Sheet>
  );
}

/** Header pill showing the server state; opens its controls. Desktop app only. */
export function ServerControl() {
  const { status } = useServer();
  const [open, setOpen] = useState(false);
  if (!CAN_HOST || !status) return null;
  const live = status.state === "running" || status.state === "external";
  return (
    <>
      <button className="status-pill" onClick={() => setOpen(true)} aria-haspopup="dialog" title="inferN server">
        <span className={`live-dot ${live ? "" : "idle"}`} style={status.state === "error" ? { background: "var(--error)", boxShadow: "none" } : undefined} />
        <strong>{LABEL[status.state]}</strong>
      </button>
      {open && <ServerSheet onClose={() => setOpen(false)} />}
    </>
  );
}

/** Shown where a screen needs the server: a one-tap start in the desktop app. */
export function ServerOffline({ what = "This device's node" }: { what?: string }) {
  const { status, busy, toggle, error } = useServer();
  if (!CAN_HOST) {
    return <div className="callout callout-warning">{what} is not reachable. Turn the server on in the inferN desktop app.</div>;
  }
  const starting = status?.state === "starting" || busy;
  return (
    <div className="callout callout-warning">
      <div className="analysis-bar">
        <span className="grow">
          {status?.state === "external" ? "A server is running outside this app but is not answering yet." : "The inferN server is off."}
          {(error || status?.error) && <span className="t-small" style={{ display: "block" }}>{error ?? status?.error}</span>}
        </span>
        {status?.state !== "external" && (
          <Button variant="primary" disabled={starting} onClick={() => void toggle(true)}>{starting ? "Starting…" : "Start server"}</Button>
        )}
      </div>
    </div>
  );
}
