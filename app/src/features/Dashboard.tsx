import { useCallback, useEffect, useState } from "react";
import { CellClient, type AuditEntry, type Device } from "../lib/cell";
import { IS_ANDROID, mesh, type Snapshot } from "../lib/mesh";
import { useMesh } from "../lib/useMesh";
import { hapticsAvailable, hapticsEnabled, setHapticsEnabled } from "../lib/haptics";
import { setSoundsEnabled, soundsEnabled } from "../lib/sound";
import { ServerOffline } from "./ServerControl";
import { useServer } from "../lib/server";
import {
  Badge,
  Button,
  Card,
  Dot,
  Stack,
  Stat,
  Switch,
  Text,
  Title,
} from "../design/components";

const cell = new CellClient();

/** What each model on this device has actually shown it can do. */
function ModelChecks({ snapshot }: { snapshot: Snapshot }) {
  const { refresh } = useMesh();
  const [busy, setBusy] = useState(false);
  const checks = snapshot.me.checks ?? [];
  const models = snapshot.me.providers.filter((p) => p.ready && p.locality === "on_device");

  async function run() {
    setBusy(true);
    try {
      await mesh.verify();
      await refresh();
    } finally {
      setBusy(false);
    }
  }

  return (
    <Card>
      <Stack gap="var(--space-3)">
        <div className="row wrap" style={{ justifyContent: "space-between", gap: "var(--space-2)" }}>
          <Title>Model checks</Title>
          <Button variant="secondary" disabled={busy || models.length === 0} onClick={() => void run()}>{busy ? "Checking…" : "Check models now"}</Button>
        </div>
        <div className="phone-hide">
          <Text size="small" muted>
            Document analysis and workflows need a model that can answer in checked JSON. A model is only used for them after it has read a short report and answered correctly.
          </Text>
        </div>
        {models.length === 0 && <Text muted>No model is ready on this device.</Text>}
        {models.map((provider) => {
          const check = checks.find((c) => c.provider_id === provider.id);
          const native = provider.features?.includes("structured") && !check;
          return (
            <div key={provider.id} className="stack" style={{ gap: 2 }}>
              <div className="row wrap" style={{ gap: "var(--space-2)" }}>
                <span style={{ fontWeight: 500 }}>{provider.label.replace(/\s*\(.*\)$/, "")} · {provider.models[0]}</span>
                {native
                  ? <Badge tone="success">fixed format built in</Badge>
                  : !check
                    ? <Badge tone="neutral">not checked yet</Badge>
                    : !check.definitive
                      ? <Badge tone="warning">could not be asked</Badge>
                      : check.structured
                        ? <Badge tone="success">passed · {check.attempts === 1 ? "first try" : `${check.attempts} tries`} · {(check.ms / 1000).toFixed(1)} s</Badge>
                        : <Badge tone="error">failed</Badge>}
                {provider.max_context_tokens && <Badge tone="neutral">{provider.max_context_tokens.toLocaleString()} token limit</Badge>}
              </div>
              {check && <Text size="small" muted>{check.detail}</Text>}
              {check && !check.structured && check.definitive && (
                <Text size="small" muted>Analysis and workflows started here run on a connected device with a capable model instead.</Text>
              )}
            </div>
          );
        })}
      </Stack>
    </Card>
  );
}

/** Phone: this device is an endpoint, so show its node, peers and activity. */
function DeviceOverview() {
  const { snapshot, live } = useMesh();
  const [haptics, setHaptics] = useState(hapticsEnabled());
  const [sounds, setSounds] = useState(soundsEnabled());

  if (!snapshot) {
    return (
      <Stack gap="var(--space-4)">
        <div className="page-head"><h1>This device</h1></div>
        <Card><Text muted>Starting up…</Text></Card>
      </Stack>
    );
  }

  const { me, peers, events } = snapshot;
  const ready = me.providers.filter((p) => p.ready);

  return (
    <Stack gap="var(--space-5)">
      <div className="page-head">
        <Stack gap="var(--space-1)">
          <h1>This device</h1>
          <Text muted>It shares its on-device model with paired devices and keeps a full copy of the library.</Text>
        </Stack>
        <Badge tone={live ? "success" : "warning"}>
          <span className={`live-dot ${live ? "" : "idle"}`} /> {live ? "live" : "reconnecting"}
        </Badge>
      </div>

      <div className="grid-stats">
        <div className="stat"><span className="t-small t-muted">Models ready</span><span className="stat-value">{ready.length}</span></div>
        <div className="stat"><span className="t-small t-muted">Devices connected</span><span className="stat-value">{peers.filter((p) => p.online).length} / {peers.length}</span></div>
        <div className="stat"><span className="t-small t-muted">Sources</span><span className="stat-value">{snapshot.knowledge?.sources ?? "–"}</span></div>
        <div className="stat"><span className="t-small t-muted">Passages</span><span className="stat-value">{snapshot.knowledge?.chunks ?? "–"}</span></div>
      </div>

      <Card>
        <Stack gap="var(--space-3)">
          <Title>{me.name}</Title>
          <Text size="small" mono muted>{me.node_id}</Text>
          <div className="row wrap" style={{ gap: "var(--space-2)" }}>
            <Badge tone="neutral">{me.platform}</Badge>
            <Badge tone={me.discovery === "active" ? "success" : "warning"}>discovery {me.discovery}</Badge>
            {me.providers.map((p) => (
              <Badge key={p.id} tone={p.ready ? (p.locality === "cloud" ? "warning" : "success") : "neutral"}>
                {p.label} · {p.ready ? p.models[0] ?? "ready" : "not ready"}
              </Badge>
            ))}
          </div>
          {me.providers.filter((p) => !p.ready).map((p) => <Text key={p.id} size="small" muted>{p.label}: {p.detail}</Text>)}
        </Stack>
      </Card>

      <ModelChecks snapshot={snapshot} />

      <Switch checked={sounds} onChange={(next) => { setSounds(next); setSoundsEnabled(next); }} label="Sounds"
        description="A chime when a device connects, pairs or leaves, a quick glide when you switch models, and a cue when the server turns on or off." />

      {hapticsAvailable() && (
        <Switch checked={haptics} onChange={(next) => { setHaptics(next); setHapticsEnabled(next); }} label="Haptic feedback"
          description="A short tap for choices, a confirmation when something finishes, a stronger buzz when a device asks to connect." />
      )}

      <Card>
        <Stack gap="var(--space-2)">
          <Title>Recent activity</Title>
          <div className="feed">
            {events.slice(0, 8).map((e, i) => (
              <div key={i} className="feed-item">
                <time>{new Date(e.ts).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}</time>
                <Badge tone="neutral">{e.kind}</Badge>
                <span>{e.message}</span>
              </div>
            ))}
          </div>
          {events.length === 0 && <Text muted>Nothing yet.</Text>}
        </Stack>
      </Card>
    </Stack>
  );
}

/** Desktop: show the cell's operational picture (devices + audit). */
function CellDashboard() {
  const { snapshot } = useMesh();
  const { status: serverStatus } = useServer();
  const [health, setHealth] = useState<{ status: string } | null>(null);
  const [devices, setDevices] = useState<Device[]>([]);
  const [audit, setAudit] = useState<AuditEntry[]>([]);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const [h, d, a] = await Promise.all([cell.health(), cell.devices(), cell.audit()]);
      setHealth(h);
      setDevices(d);
      setAudit(a.slice(-40).reverse());
      setError(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, []);

  useEffect(() => {
    load();
    const timer = setInterval(load, 8000);
    return () => clearInterval(timer);
  }, [load, serverStatus?.state]);

  const activeCount = devices.filter((d) => d.status === "Active").length;

  return (
    <Stack gap="var(--space-5)">
      <div className="page-head">
        <Stack gap="var(--space-1)">
          <h1>Overview</h1>
          <Text muted>This computer acts as the hub: its sensors, its decisions and a record of everything that happened.</Text>
        </Stack>
      </div>

      {error ? (
        <ServerOffline what="The hub" />
      ) : (
        <>
          {snapshot && <ModelChecks snapshot={snapshot} />}

          <div className="grid-stats">
            <Stat label="Hub" value={health?.status === "ok" ? "Online" : "—"} />
            <Stat label="Sensor devices" value={`${activeCount} / ${devices.length}`} />
            <Stat label="Devices connected" value={snapshot ? `${snapshot.peers.filter((p) => p.online).length} / ${snapshot.peers.length}` : "—"} />
            <Stat label="Shared sources" value={snapshot?.knowledge?.sources ?? "—"} />
          </div>

          <Card>
            <Stack gap="var(--space-3)">
              <Title>Devices</Title>
              {devices.length === 0 ? (
                <Text muted>No devices enrolled.</Text>
              ) : (
                <table className="table">
                  <thead>
                    <tr><th>Device</th><th>Status</th><th>Zones</th><th>Key</th><th></th></tr>
                  </thead>
                  <tbody>
                    {devices.map((d) => (
                      <tr key={d.device_id}>
                        <td className="mono">{d.device_id}</td>
                        <td><Badge tone={d.status === "Active" ? "success" : "error"}>{d.status}</Badge></td>
                        <td>{d.zones.length ? d.zones.join(", ") : "all"}</td>
                        <td className="mono t-muted">{d.public_key.slice(0, 12)}…</td>
                        <td>
                          {d.status === "Active" && (
                            <Button variant="ghost" onClick={async () => { await cell.revoke(d.device_id); load(); }}>
                              Revoke
                            </Button>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </Stack>
          </Card>

          <Card>
            <Stack gap="var(--space-3)">
              <Title>Audit trail</Title>
              {audit.length === 0 ? (
                <Text muted>No events yet.</Text>
              ) : (
                <div className="panel-list">
                  {audit.map((e, i) => (
                    <div className="panel-item" key={i}>
                      <Dot color={stageColor(e.stage)} />
                      <Stack gap="0" className="grow">
                        <Text size="small" mono muted>
                          {e.stage} · {new Date(e.timestamp_unix_ms).toLocaleTimeString()}
                        </Text>
                        <Text size="small">{e.message}</Text>
                      </Stack>
                    </div>
                  ))}
                </div>
              )}
            </Stack>
          </Card>
        </>
      )}
    </Stack>
  );
}

export function Dashboard() {
  return IS_ANDROID ? <DeviceOverview /> : <CellDashboard />;
}

function stageColor(stage: string): string {
  switch (stage) {
    case "verify": return "var(--info)";
    case "authorize": return "var(--accent)";
    case "policy": return "var(--warning)";
    case "infer": return "var(--success)";
    default: return "var(--fg-faint)";
  }
}
