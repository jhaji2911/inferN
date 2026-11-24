import { useCallback, useEffect, useState } from "react";
import { Badge, Button, Card, Input, Stack, Switch, Text, TextArea, Title } from "../design/components";
import { Icon } from "../design/icons";
import { Sheet } from "../design/Sheet";
import { haptic } from "../lib/haptics";
import { devices, show, type Attribute, type Command, type Control, type DeviceSummary, type DeviceView, type Module, type Permission } from "../lib/devices";
import type { PeerView } from "../lib/mesh";
import { useMesh, useTick } from "../lib/useMesh";
import { ServerOffline } from "./ServerControl";

const PERMISSIONS: { value: Permission; label: string; detail: string }[] = [
  { value: "allowed", label: "Allowed", detail: "Runs when asked" },
  { value: "ask", label: "Ask", detail: "Waits for a person to approve" },
  { value: "blocked", label: "Blocked", detail: "Never runs" },
];

const COMMAND_TONE: Record<Command["status"], "success" | "warning" | "error" | "neutral" | "info"> = {
  pending: "warning",
  queued: "info",
  sent: "info",
  done: "success",
  denied: "neutral",
  failed: "error",
};

function ago(ts: number | undefined, now: number): string {
  if (!ts) return "no value yet";
  const s = Math.max(0, Math.round((now - ts) / 1000));
  if (s < 60) return `${s} s ago`;
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  return `${Math.round(s / 3600)} h ago`;
}

function errorText(cause: unknown): string {
  return cause instanceof Error ? cause.message : String(cause);
}

/** One attribute: its value, and for numbers a way to watch it. Simulated on/off attributes can be flipped by hand. */
function AttributeTile({ device, attribute, onWatch, onChanged }: { device: DeviceView; attribute: Attribute; onWatch: () => void; onChanged: () => void }) {
  const now = useTick(true, 5000);
  const sample = device.values[attribute.key];
  const flippable = attribute.kind === "bool" && attribute.feed.kind === "simulated";
  return (
    <div className="stat attr-tile">
      <span className="t-small t-muted">{attribute.label}</span>
      <span className="stat-value">{show(sample?.value, attribute.unit)}</span>
      <span className="t-small t-faint attr-sub">{ago(sample?.ts, now)}{sample ? ` · ${sample.source}` : ""}</span>
      {flippable && (
        <button className="attr-action" onClick={() => void devices.values(device.id, { [attribute.key]: !(sample?.value === true) }, "simulated by hand").then(onChanged)}>
          Simulate {sample?.value === true ? "off" : "on"}
        </button>
      )}
      {attribute.kind === "number" && (attribute.watch
        ? <span className="attr-action t-faint"><Icon name="eye" small /> Watched</span>
        : <button className="attr-action" onClick={onWatch}><Icon name="eye" small /> Watch</button>)}
    </div>
  );
}

/** A control, its permission, and whatever input its kind needs. */
function ControlRow({ device, control, onChanged, onError }: { device: DeviceView; control: Control; onChanged: (command?: Command) => void; onError: (message: string) => void }) {
  const [busy, setBusy] = useState(false);
  const [number, setNumber] = useState("");
  const current = device.values[control.key]?.value;
  const blocked = control.permission === "blocked";

  async function run(value: unknown) {
    setBusy(true);
    try {
      const { command } = await devices.actuate(device.id, control.key, value);
      haptic(command.status === "failed" || command.status === "denied" ? "error" : "selection");
      onChanged(command);
    } catch (cause) {
      onError(errorText(cause));
    } finally {
      setBusy(false);
    }
  }

  async function setPermission(permission: Permission) {
    try {
      await devices.permission(device.id, control.key, permission);
      onChanged();
    } catch (cause) {
      onError(errorText(cause));
    }
  }

  const note = control.permission === "ask" ? "Asks for approval first" : blocked ? "Blocked" : control.description;
  let input;
  switch (control.kind) {
    case "bool":
      input = <Switch checked={current === true} disabled={busy || blocked || !device.enabled} label={control.label} description={note || undefined} onChange={(on) => void run(on)} />;
      break;
    case "choice":
      input = (
        <div className="control-line">
          <span className="grow"><span className="t-body">{control.label}</span>{note && <span className="t-small t-muted switch-description">{note}</span>}</span>
          <select className="select" value={typeof current === "string" ? current : ""} disabled={busy || blocked || !device.enabled} aria-label={control.label} onChange={(e) => void run(e.target.value)}>
            {typeof current !== "string" && <option value="">Choose…</option>}
            {control.options.map((option) => <option key={option} value={option}>{option}</option>)}
          </select>
        </div>
      );
      break;
    case "number":
      input = (
        <div className="control-line">
          <span className="grow"><span className="t-body">{control.label}</span><span className="t-small t-muted switch-description">{note || `Now ${show(current, control.unit)}`}</span></span>
          <div style={{ width: 84 }}><Input inputMode="decimal" placeholder={control.unit} value={number} aria-label={control.label} onChange={(e) => setNumber(e.target.value)} /></div>
          <Button variant="secondary" disabled={busy || blocked || !number.trim() || !device.enabled} onClick={() => void run(number).then(() => setNumber(""))}>Set</Button>
        </div>
      );
      break;
    default:
      input = (
        <div className="control-line">
          <span className="grow"><span className="t-body">{control.label}</span>{note && <span className="t-small t-muted switch-description">{note}</span>}</span>
          <Button variant="secondary" disabled={busy || blocked || !device.enabled} onClick={() => void run(null)}>{control.label}</Button>
        </div>
      );
  }
  return (
    <div className="control-row">
      <div className="grow" style={{ minWidth: 0 }}>{input}</div>
      <select className="select permission-select" value={control.permission} aria-label={`Who may use ${control.label}`} title={PERMISSIONS.find((p) => p.value === control.permission)?.detail}
        onChange={(e) => void setPermission(e.target.value as Permission)}>
        {PERMISSIONS.map((p) => <option key={p.value} value={p.value}>{p.label}</option>)}
      </select>
    </div>
  );
}

function CommandLine({ command, onDecide }: { command: Command; onDecide?: (approve: boolean) => void }) {
  const now = useTick(true, 5000);
  const value = command.value === null ? "" : ` → ${show(command.value)}`;
  return (
    <div className="command-line">
      <span className="grow" style={{ minWidth: 0 }}>
        <span className="t-body">{command.device_name}: {command.label}{value}</span>
        <span className="t-small t-muted switch-description">{command.detail || command.status} · {command.by}{command.decided_by && command.decided_by !== command.by ? `, decided by ${command.decided_by}` : ""} · {ago(command.at, now)}</span>
      </span>
      {onDecide ? (
        <span className="row" style={{ gap: 6 }}>
          <Button variant="primary" onClick={() => onDecide(true)}>Approve</Button>
          <Button variant="ghost" onClick={() => onDecide(false)}>Deny</Button>
        </span>
      ) : <Badge tone={COMMAND_TONE[command.status]}>{command.status}</Badge>}
    </div>
  );
}

function DeviceCard({ device, onWatch, onRemove, onChanged }: { device: DeviceView; onWatch: (attribute: Attribute) => void; onRemove: () => void; onChanged: () => void }) {
  const [message, setMessage] = useState<{ tone: "error" | "warning"; text: string } | null>(null);
  const changed = (command?: Command) => {
    if (command?.status === "failed" || command?.status === "denied") setMessage({ tone: "error", text: command.detail });
    else if (command?.status === "pending") setMessage({ tone: "warning", text: `${command.label} is waiting for approval below.` });
    else setMessage(null);
    onChanged();
  };
  return (
    <Card>
      <Stack gap="var(--space-3)">
        <div className="row wrap" style={{ justifyContent: "space-between", gap: "var(--space-2)" }}>
          <div style={{ minWidth: 0 }}>
            <Title>{device.name}</Title>
            <Text size="small" muted>{device.zone || "No zone"} · {device.module}</Text>
          </div>
          <span className="row" style={{ gap: 6 }}>
            {device.simulated && <Badge tone="info">Simulated</Badge>}
            <button className="icon-btn" onClick={onRemove} aria-label={`Remove ${device.name}`}><Icon name="trash" small /></button>
          </span>
        </div>
        {device.description && <Text size="small" muted>{device.description}</Text>}
        {device.attributes.length > 0 && (
          <div className="attr-grid">
            {device.attributes.map((a) => <AttributeTile key={a.key} device={device} attribute={a} onWatch={() => onWatch(a)} onChanged={onChanged} />)}
          </div>
        )}
        {device.controls.length > 0 && (
          <Stack gap="var(--space-1)">
            <span className="section-label">Controls · who may use them</span>
            {device.controls.map((c) => <ControlRow key={c.key} device={device} control={c} onChanged={changed} onError={(text) => setMessage({ tone: "error", text })} />)}
          </Stack>
        )}
        {device.controls.length === 0 && <Text size="small" muted>Read only: inferN can see these values but cannot change anything on this device.</Text>}
        {message && <div className={`callout callout-${message.tone}`} role="status">{message.text}</div>}
      </Stack>
    </Card>
  );
}

/** Equipment on a paired device: what it shares, view only. */
function RemoteCard({ device, peer }: { device: DeviceSummary; peer: PeerView }) {
  const now = useTick(true, 5000);
  return (
    <Card>
      <Stack gap="var(--space-3)">
        <div>
          <Title>{device.name}</Title>
          <Text size="small" muted>{device.zone || "No zone"} · {device.module} · on {peer.name}{peer.online ? "" : " (offline, last known)"}</Text>
        </div>
        <div className="attr-grid">
          {device.attributes.map((a) => (
            <div key={a.key} className="stat attr-tile">
              <span className="t-small t-muted">{a.label}</span>
              <span className="stat-value">{show(a.value, a.unit)}</span>
              <span className="t-small t-faint attr-sub">{ago(a.ts, now)}</span>
            </div>
          ))}
        </div>
        {device.controls.length > 0 && (
          <Text size="small" muted>Controls: {device.controls.map((c) => `${c.label} (${c.permission ?? "ask"})`).join(", ")}</Text>
        )}
      </Stack>
    </Card>
  );
}

function AddSheet({ onClose, onAdded }: { onClose: () => void; onAdded: () => void }) {
  const [modules, setModules] = useState<Module[] | null>(null);
  const [zone, setZone] = useState("");
  const [manifest, setManifest] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    devices.modules().then((r) => setModules(r.modules)).catch((cause) => setError(errorText(cause)));
  }, []);

  async function add(action: () => Promise<unknown>) {
    setBusy(true);
    setError(null);
    try {
      await action();
      haptic("success");
      onAdded();
      onClose();
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setBusy(false);
    }
  }

  function fromManifest() {
    let parsed: unknown;
    try {
      parsed = JSON.parse(manifest);
    } catch (cause) {
      setError(`That is not JSON: ${errorText(cause)}`);
      return;
    }
    void add(() => devices.save(parsed as Record<string, unknown>));
  }

  return (
    <Sheet title="Add equipment" onClose={onClose}>
      <div className="field"><label htmlFor="d-zone">Zone (optional)</label><Input id="d-zone" placeholder="Home, Line 2, Ward B…" value={zone} onChange={(e) => setZone(e.target.value)} /></div>
      <span className="section-label">Built-in modules</span>
      {!modules && !error && <Text size="small" muted>Loading…</Text>}
      {modules?.map((m) => (
        <button key={m.id} className="more-item" disabled={busy} onClick={() => void add(() => devices.fromModule(m.id, undefined, zone || undefined))}>
          <span className="more-icon"><Icon name={m.id === "room-circuits" ? "bolt" : "sliders"} /></span>
          <span className="grow">
            <span className="more-name">{m.name} <Badge tone="info">Simulated</Badge></span>
            <span className="t-small t-muted">{m.description}</span>
          </span>
        </button>
      ))}
      <span className="section-label">From a driver's manifest</span>
      <Text size="small" muted>
        A driver describes its device as JSON: <span className="t-mono">name</span>, <span className="t-mono">attributes</span> (fed by <span className="t-mono">push</span> or <span className="t-mono">http</span>) and <span className="t-mono">controls</span> (sent to the <span className="t-mono">driver</span> or an <span className="t-mono">http</span> address). Controls start at Ask unless the manifest says otherwise.
      </Text>
      <TextArea rows={6} className="t-mono" placeholder={'{ "name": "Coolant pump", "attributes": [{ "key": "flow", "kind": "number", "unit": "l/min" }], "controls": [{ "key": "run", "kind": "bool" }] }'} value={manifest} onChange={(e) => setManifest(e.target.value)} aria-label="Device manifest" />
      {error && <div className="callout callout-error" role="alert">{error}</div>}
      <div className="row" style={{ gap: "var(--space-2)" }}>
        <Button variant="primary" disabled={busy || !manifest.trim()} onClick={fromManifest}>Register device</Button>
        <Button variant="ghost" onClick={onClose}>Cancel</Button>
      </div>
    </Sheet>
  );
}

function WatchSheet({ device, attribute, onClose, onDone }: { device: DeviceView; attribute: Attribute; onClose: () => void; onDone: () => void }) {
  const [min, setMin] = useState("");
  const [max, setMax] = useState("");
  const [error, setError] = useState<string | null>(null);
  const num = (text: string) => (text.trim() === "" ? null : Number(text.replace(",", ".")));

  async function start() {
    try {
      await devices.watch(device.id, attribute.key, num(min), num(max));
      onDone();
      onClose();
    } catch (cause) {
      setError(errorText(cause));
    }
  }

  return (
    <Sheet title={`Watch ${attribute.label}`} onClose={onClose}>
      <Text size="small" muted>
        Every value of {device.name}'s {attribute.label.toLowerCase()} climbs the watch ladder: the rules, then the small model, then people. It appears on the Watch screen.
      </Text>
      <div className="row wrap" style={{ gap: "var(--space-2)" }}>
        <div className="field" style={{ width: 130 }}><label htmlFor="dw-min">Lowest {attribute.unit}</label><Input id="dw-min" inputMode="decimal" value={min} onChange={(e) => setMin(e.target.value)} /></div>
        <div className="field" style={{ width: 130 }}><label htmlFor="dw-max">Highest {attribute.unit}</label><Input id="dw-max" inputMode="decimal" value={max} onChange={(e) => setMax(e.target.value)} /></div>
      </div>
      {error && <div className="callout callout-error" role="alert">{error}</div>}
      <div className="row" style={{ gap: "var(--space-2)" }}>
        <Button variant="primary" disabled={!min.trim() && !max.trim()} onClick={() => void start()}>Start watching</Button>
        <Button variant="ghost" onClick={onClose}>Cancel</Button>
      </div>
    </Sheet>
  );
}

export function EquipmentPanel() {
  const { snapshot } = useMesh();
  const [list, setList] = useState<DeviceView[] | null>(null);
  const [commands, setCommands] = useState<Command[]>([]);
  const [offline, setOffline] = useState(false);
  const [adding, setAdding] = useState(false);
  const [watching, setWatching] = useState<{ device: DeviceView; attribute: Attribute } | null>(null);

  const load = useCallback(async () => {
    try {
      const r = await devices.list();
      setList(r.devices);
      setCommands(r.commands);
      setOffline(false);
    } catch {
      setOffline(true);
    }
  }, []);

  const eventStamp = snapshot?.events[0]?.ts;
  useEffect(() => void load(), [load, eventStamp]);
  useEffect(() => {
    const timer = setInterval(() => void load(), 3000);
    return () => clearInterval(timer);
  }, [load]);

  if (offline && !list) {
    return <Stack gap="var(--space-4)"><div className="page-head"><h1>Equipment</h1></div><ServerOffline /></Stack>;
  }
  const me = snapshot?.me.name ?? "this device";
  const remote = (snapshot?.peers ?? []).filter((peer) => (peer.devices ?? []).length > 0);
  const pending = commands.filter((c) => c.status === "pending");
  const recent = commands.filter((c) => c.status !== "pending").slice(0, 8);
  const total = (list?.length ?? 0) + remote.reduce((sum, peer) => sum + (peer.devices?.length ?? 0), 0);

  async function decide(command: Command, approve: boolean) {
    await devices.decide(command.id, approve).catch(() => {});
    void load();
  }

  async function remove(device: DeviceView) {
    await devices.remove(device.id).catch(() => {});
    void load();
  }

  return (
    <Stack gap="var(--space-5)">
      <div className="page-head">
        <Stack gap="var(--space-1)">
          <h1>Equipment</h1>
          <span className="t-body t-muted keep">
            {total > 0
              ? `${total} device${total === 1 ? "" : "s"} across ${1 + remote.length} node${remote.length ? "s" : ""}${pending.length ? `, ${pending.length} waiting for approval` : ""}.`
              : "What this device can sense and control, and who may use each control."}
          </span>
        </Stack>
        <Button variant="primary" onClick={() => setAdding(true)}><Icon name="plus" small /> Add equipment</Button>
      </div>

      {pending.length > 0 && (
        <Card>
          <Stack gap="var(--space-2)">
            <span className="section-label">Waiting for approval</span>
            {pending.map((c) => <CommandLine key={c.id} command={c} onDecide={(approve) => void decide(c, approve)} />)}
          </Stack>
        </Card>
      )}

      {list && total === 0 && (
        <Card>
          <Stack gap="var(--space-3)">
            <Title>Onboard a device</Title>
            <Text size="small" muted>
              A module describes what a device reports (its attributes) and what it accepts (its controls). Start with a simulated robot vacuum and the room circuits it can read, or register a real device from its driver's manifest.
            </Text>
            <div><Button variant="primary" onClick={() => setAdding(true)}><Icon name="plus" small /> Add equipment</Button></div>
          </Stack>
        </Card>
      )}

      {list && list.length > 0 && (
        <section className="stack" style={{ gap: "var(--space-3)" }} aria-label={`Equipment on ${me}`}>
          <span className="section-label">On this device · {me}</span>
          <div className="watch-grid">
            {list.map((d) => <DeviceCard key={d.id} device={d} onWatch={(attribute) => setWatching({ device: d, attribute })} onRemove={() => void remove(d)} onChanged={() => void load()} />)}
          </div>
        </section>
      )}

      {remote.map((peer) => (
        <section key={peer.node_id} className="stack" style={{ gap: "var(--space-3)" }} aria-label={`Equipment on ${peer.name}`}>
          <span className="section-label">On {peer.name}{peer.online ? "" : " · offline"}</span>
          <div className="watch-grid">
            {(peer.devices ?? []).map((d) => <RemoteCard key={d.id} device={d} peer={peer} />)}
          </div>
        </section>
      ))}

      {recent.length > 0 && (
        <section className="stack" style={{ gap: "var(--space-2)" }} aria-label="Recent commands">
          <span className="section-label">Recent commands</span>
          <div className="watch-list">
            {recent.map((c) => <CommandLine key={c.id} command={c} />)}
          </div>
        </section>
      )}

      {adding && <AddSheet onClose={() => setAdding(false)} onAdded={() => void load()} />}
      {watching && <WatchSheet device={watching.device} attribute={watching.attribute} onClose={() => setWatching(null)} onDone={() => void load()} />}
    </Stack>
  );
}
