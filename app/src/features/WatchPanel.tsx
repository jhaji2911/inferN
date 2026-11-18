import { useCallback, useEffect, useRef, useState } from "react";
import { Badge, Button, Card, Input, Stack, Text, Title } from "../design/components";
import { Icon } from "../design/icons";
import { Sheet } from "../design/Sheet";
import { haptic } from "../lib/haptics";
import { useMesh, useTick } from "../lib/useMesh";
import { watches, type Assessment, type LadderStep, type Watch, type WatchStatus, type WatchView } from "../lib/watches";
import { ServerOffline } from "./ServerControl";

const STATUS: Record<WatchStatus, { label: string; tone: "success" | "warning" | "error" | "neutral" }> = {
  normal: { label: "Normal", tone: "success" },
  watching: { label: "Watching", tone: "warning" },
  alert: { label: "Alert", tone: "error" },
  unknown: { label: "No readings", tone: "neutral" },
};

const LEVELS = [
  { level: 0, name: "Sense", what: "Read the display" },
  { level: 1, name: "Rules", what: "Limits, trend, unreadable" },
  { level: 2, name: "Local model", what: "Small model on this device" },
  { level: 3, name: "Escalate", what: "Stronger device checks the procedures" },
  { level: 4, name: "People", what: "Alert every paired device" },
];

function outcomeTone(outcome: string): string {
  if (["ok"].includes(outcome)) return "var(--success)";
  if (["flag", "watch", "unreadable"].includes(outcome)) return "var(--warning)";
  if (["alert", "breach", "failed"].includes(outcome)) return "var(--error)";
  return "var(--fg-faint)";
}

function ago(ts: number, now: number): string {
  const s = Math.max(0, Math.round((now - ts) / 1000));
  if (s < 60) return `${s} s ago`;
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  return `${Math.round(s / 3600)} h ago`;
}

/** Recent values with the safe band shaded. */
function Sparkline({ watch }: { watch: WatchView }) {
  const points = watch.series;
  if (points.length < 2) return <div className="spark-empty t-small t-faint">The chart fills in as readings arrive.</div>;
  const values = points.map(([, v]) => v);
  const lo = Math.min(...values, watch.min ?? Infinity) - 1;
  const hi = Math.max(...values, watch.max ?? -Infinity) + 1;
  const [t0, t1] = [points[0][0], points[points.length - 1][0]];
  const W = 600, H = 120;
  const x = (t: number) => ((t - t0) / Math.max(1, t1 - t0)) * W;
  const y = (v: number) => H - ((v - lo) / Math.max(0.01, hi - lo)) * H;
  const path = points.map(([t, v], i) => `${i ? "L" : "M"}${x(t).toFixed(1)},${y(v).toFixed(1)}`).join(" ");
  const bandTop = y(watch.max ?? hi);
  const bandBottom = y(watch.min ?? lo);
  return (
    <svg className="spark" viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" role="img"
      aria-label={`Last ${points.length} readings, from ${values[0]} to ${values[values.length - 1]} °C`}>
      <rect x="0" y={bandTop} width={W} height={Math.max(0, bandBottom - bandTop)} className="spark-band" />
      <path d={path} className="spark-line" vectorEffect="non-scaling-stroke" />
      <circle cx={x(t1)} cy={y(values[values.length - 1])} r="4" className="spark-dot" />
    </svg>
  );
}

/** What each level of the ladder did with the latest reading. */
function Ladder({ assessment }: { assessment: Assessment | null }) {
  const byLevel = new Map<number, LadderStep>((assessment?.steps ?? []).map((step) => [step.level, step]));
  return (
    <ol className="ladder" aria-label="How the latest reading was decided">
      {LEVELS.map((level) => {
        const step = byLevel.get(level.level);
        return (
          <li key={level.level} className={step ? "reached" : "idle"}>
            <span className="ladder-dot" style={step ? { background: outcomeTone(step.outcome) } : undefined} aria-hidden="true" />
            <div className="grow" style={{ minWidth: 0 }}>
              <div className="row" style={{ gap: 8, justifyContent: "space-between" }}>
                <span className="ladder-name">{level.level}. {level.name}</span>
                {step && <span className="t-small t-faint t-mono">{step.outcome}{step.took_ms >= 50 ? ` · ${(step.took_ms / 1000).toFixed(1)} s` : ""}</span>}
              </div>
              <div className="t-small t-muted">{step ? step.detail : `Not needed. ${level.what}.`}</div>
              {step?.by && <div className="t-small t-faint">{step.by}</div>}
            </div>
          </li>
        );
      })}
    </ol>
  );
}

function WatchCard({ watch, onCamera, onEdit, onChanged }: { watch: WatchView; onCamera: () => void; onEdit: () => void; onChanged: () => void }) {
  const now = useTick(true, 5000);
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const status = watch.latest ? watch.assessment?.status ?? "unknown" : "unknown";
  const paused = !watch.enabled;

  async function addReading() {
    const number = Number(value.replace(",", "."));
    if (!Number.isFinite(number)) return;
    setBusy(true);
    setError(null);
    try {
      await watches.reading(watch.id, number);
      setValue("");
      onChanged();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Card>
      <Stack gap="var(--space-3)">
        <div className="row wrap" style={{ justifyContent: "space-between", gap: "var(--space-2)" }}>
          <div>
            <Title>{watch.name}</Title>
            <Text size="small" muted>{watch.zone || "No zone"} · safe {watch.min ?? "–"} to {watch.max ?? "–"} °C · breach after {watch.sustain_minutes} min</Text>
          </div>
          <div className="row" style={{ gap: 6 }}>
            {paused && <Badge tone="neutral">Paused</Badge>}
            <Badge tone={STATUS[status].tone}>{STATUS[status].label}</Badge>
          </div>
        </div>
        <div className="watch-now">
          <span className="watch-value">{watch.latest?.value != null ? `${watch.latest.value}` : "–"}<small> °C</small></span>
          <span className="t-small t-muted">
            {watch.latest ? `${ago(watch.latest.ts, now)} · ${watch.latest.source}${watch.latest.value == null ? " · unreadable" : ""}` : "No readings yet"}
          </span>
        </div>
        <Sparkline watch={watch} />
        <Ladder assessment={watch.assessment} />
        {error && <div className="callout callout-error" role="alert">{error}</div>}
        <div className="row wrap" style={{ gap: "var(--space-2)" }}>
          <Button variant="primary" onClick={onCamera}><Icon name="eye" small /> Watch with camera</Button>
          <div className="row" style={{ gap: 6 }}>
            <div style={{ width: 96 }}>
              <Input inputMode="decimal" placeholder="°C" value={value} aria-label={`Add a reading for ${watch.name}`}
                onChange={(event) => setValue(event.target.value)} onKeyDown={(event) => event.key === "Enter" && void addReading()} />
            </div>
            <Button variant="secondary" disabled={busy || !value.trim()} onClick={() => void addReading()}>Add reading</Button>
          </div>
          <span className="grow" />
          <button className="icon-btn" onClick={onEdit} aria-label={`Edit ${watch.name}`}><Icon name="sliders" small /></button>
        </div>
      </Stack>
    </Card>
  );
}

/** Points this device's camera at the display and sends a frame on the watch's schedule. */
function CameraSheet({ watch, onClose, onChanged }: { watch: WatchView; onClose: () => void; onChanged: () => void }) {
  const video = useRef<HTMLVideoElement>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [last, setLast] = useState<Assessment | null>(null);
  const [sending, setSending] = useState(false);
  const [count, setCount] = useState(0);
  const sendingRef = useRef(false);

  const capture = useCallback(async () => {
    const element = video.current;
    if (!element || !element.videoWidth || sendingRef.current) return;
    sendingRef.current = true;
    setSending(true);
    try {
      const scale = Math.min(1, 1280 / Math.max(element.videoWidth, element.videoHeight));
      const canvas = document.createElement("canvas");
      canvas.width = Math.round(element.videoWidth * scale);
      canvas.height = Math.round(element.videoHeight * scale);
      canvas.getContext("2d")?.drawImage(element, 0, 0, canvas.width, canvas.height);
      const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/jpeg", 0.85));
      if (!blob) return;
      const { assessment } = await watches.frame(watch.id, blob);
      setLast(assessment);
      setCount((n) => n + 1);
      setProblem(null);
      if (assessment.status === "alert") haptic("error");
      onChanged();
    } catch (cause) {
      setProblem(cause instanceof Error ? cause.message : String(cause));
    } finally {
      sendingRef.current = false;
      setSending(false);
    }
  }, [watch.id, onChanged]);

  useEffect(() => {
    let stream: MediaStream | null = null;
    let lock: { release: () => Promise<void> } | null = null;
    let timer: number | undefined;
    (async () => {
      try {
        stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: "environment", width: { ideal: 1280 } }, audio: false });
        if (video.current) {
          video.current.srcObject = stream;
          await video.current.play().catch(() => {});
        }
        // Keep the screen on while it watches.
        lock = await (navigator as unknown as { wakeLock?: { request: (type: string) => Promise<{ release: () => Promise<void> }> } }).wakeLock?.request("screen").catch(() => null) ?? null;
        // Watching again: a feed that then stops is worth an alert.
        if (!watch.enabled) void watches.save({ ...watch, enabled: true }).catch(() => {});
        window.setTimeout(() => void capture(), 1500);
        timer = window.setInterval(() => void capture(), Math.max(5, watch.interval_s) * 1000);
      } catch (cause) {
        const name = cause instanceof Error ? cause.name : "";
        setProblem(name === "NotAllowedError" ? "Camera access was refused. Allow the camera for inferN in the system settings." : `No camera available: ${cause instanceof Error ? cause.message : String(cause)}`);
      }
    })();
    return () => {
      window.clearInterval(timer);
      stream?.getTracks().forEach((track) => track.stop());
      void lock?.release().catch(() => {});
    };
  }, [capture, watch.interval_s]);

  const sense = last?.steps.find((step) => step.level === 0);
  return (
    <Sheet title={`Watching ${watch.name}`} onClose={onClose}>
      <video ref={video} className="watch-video" playsInline muted autoPlay aria-label="Camera view of the display" />
      <Text size="small" muted>
        Point the camera at the display and leave this screen open. A frame is read on this device every {watch.interval_s} s; nothing is uploaded anywhere else.
      </Text>
      {problem && <div className="callout callout-error" role="alert">{problem}</div>}
      {sense && (
        <div className="kv">
          <span>Last read</span><span>{sense.detail}</span>
          <span>Decision</span><span>{STATUS[last!.status].label}{last!.steps.length > 2 ? ` (reached level ${Math.max(...last!.steps.map((s) => s.level))})` : ""}</span>
          <span>Frames</span><span>{count}</span>
        </div>
      )}
      <div className="row" style={{ gap: "var(--space-2)" }}>
        <Button variant="secondary" disabled={sending} onClick={() => void capture()}>{sending ? "Reading…" : "Read now"}</Button>
        <Button variant="ghost" onClick={() => void watches.save({ ...watch, enabled: false }).catch(() => {}).finally(() => { onChanged(); onClose(); })}>Stop watching</Button>
      </div>
    </Sheet>
  );
}

const PRODUCTS = ["pharma", "dairy", "meat", "produce", "frozen", "other"];

function EditSheet({ watch, onClose, onSaved }: { watch: Partial<Watch> | null; onClose: () => void; onSaved: () => void }) {
  const [draft, setDraft] = useState<Partial<Watch>>(watch ?? { name: "Vaccine fridge", zone: "Store room", product: "pharma", min: 2, max: 8, sustain_minutes: 10, interval_s: 30, workflow: "cold-chain-triage" });
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const num = (text: string) => (text.trim() === "" ? null : Number(text.replace(",", ".")));

  async function save() {
    setBusy(true);
    setError(null);
    try {
      await watches.save(draft);
      onSaved();
      onClose();
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  async function remove() {
    if (!draft.id) return;
    await watches.remove(draft.id);
    onSaved();
    onClose();
  }

  return (
    <Sheet title={draft.id ? `Edit ${draft.name}` : "New watch"} onClose={onClose}>
      <div className="field"><label htmlFor="w-name">Name</label><Input id="w-name" value={draft.name ?? ""} onChange={(e) => setDraft({ ...draft, name: e.target.value })} /></div>
      <div className="field"><label htmlFor="w-zone">Zone</label><Input id="w-zone" value={draft.zone ?? ""} onChange={(e) => setDraft({ ...draft, zone: e.target.value })} /></div>
      <div className="row wrap" style={{ gap: "var(--space-2)" }}>
        <div className="field" style={{ width: 110 }}><label htmlFor="w-min">Lowest °C</label><Input id="w-min" inputMode="decimal" value={draft.min ?? ""} onChange={(e) => setDraft({ ...draft, min: num(e.target.value) })} /></div>
        <div className="field" style={{ width: 110 }}><label htmlFor="w-max">Highest °C</label><Input id="w-max" inputMode="decimal" value={draft.max ?? ""} onChange={(e) => setDraft({ ...draft, max: num(e.target.value) })} /></div>
        <div className="field" style={{ width: 150 }}><label htmlFor="w-sustain">Breach after (min)</label><Input id="w-sustain" inputMode="numeric" value={draft.sustain_minutes ?? 10} onChange={(e) => setDraft({ ...draft, sustain_minutes: Number(e.target.value.replace(/\D/g, "")) || 0 })} /></div>
        <div className="field" style={{ width: 150 }}><label htmlFor="w-interval">Read every (s)</label><Input id="w-interval" inputMode="numeric" value={draft.interval_s ?? 30} onChange={(e) => setDraft({ ...draft, interval_s: Number(e.target.value.replace(/\D/g, "")) || 30 })} /></div>
      </div>
      <div className="field">
        <label htmlFor="w-product">What it stores</label>
        <select id="w-product" className="select" value={draft.product ?? "pharma"} onChange={(e) => setDraft({ ...draft, product: e.target.value })}>
          {PRODUCTS.map((p) => <option key={p} value={p}>{p}</option>)}
        </select>
        <span className="t-small t-faint">On a breach, a stronger device runs the cold-chain triage workflow for this product against your procedures.</span>
      </div>
      {error && <div className="callout callout-error" role="alert">{error}</div>}
      <div className="row" style={{ gap: "var(--space-2)" }}>
        <Button variant="primary" disabled={busy} onClick={() => void save()}>{draft.id ? "Save" : "Create watch"}</Button>
        <Button variant="ghost" onClick={onClose}>Cancel</Button>
        <span className="grow" />
        {draft.id && <Button variant="ghost" onClick={() => void remove()}><Icon name="trash" small /> Delete</Button>}
      </div>
    </Sheet>
  );
}

export function WatchPanel() {
  const { snapshot } = useMesh();
  const [list, setList] = useState<WatchView[] | null>(null);
  const [offline, setOffline] = useState(false);
  const [editing, setEditing] = useState<Partial<Watch> | null | "new">(null);
  const [camera, setCamera] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setList((await watches.list()).watches);
      setOffline(false);
    } catch {
      setOffline(true);
    }
  }, []);

  // Reload on mesh events (a watch changed state, an alert arrived) and every few seconds.
  const eventStamp = snapshot?.events[0]?.ts;
  useEffect(() => void load(), [load, eventStamp]);
  useEffect(() => {
    const timer = setInterval(() => void load(), 4000);
    return () => clearInterval(timer);
  }, [load]);

  if (offline && !list) {
    return <Stack gap="var(--space-4)"><div className="page-head"><h1>Watch</h1></div><ServerOffline /></Stack>;
  }
  const watching = list?.find((w) => w.id === camera) ?? null;

  return (
    <Stack gap="var(--space-5)">
      <div className="page-head">
        <Stack gap="var(--space-1)">
          <h1>Watch</h1>
          <Text muted>A device keeps an eye on something and calls a person only when it matters. Cheap checks first; a model only when the rules are unsure.</Text>
        </Stack>
        <Button variant="primary" onClick={() => setEditing("new")}><Icon name="plus" small /> New watch</Button>
      </div>

      {list && list.length === 0 && (
        <Card>
          <Stack gap="var(--space-3)">
            <Title>How a watch decides</Title>
            <Ladder assessment={null} />
            <Text size="small" muted>Prop a phone in front of a fridge display, or send readings from a sensor. Most readings stop at the rules and cost nothing.</Text>
            <div><Button variant="primary" onClick={() => setEditing("new")}><Icon name="plus" small /> Watch a fridge</Button></div>
          </Stack>
        </Card>
      )}

      <div className="watch-grid">
        {list?.map((watch) => (
          <WatchCard key={watch.id} watch={watch} onCamera={() => setCamera(watch.id)} onEdit={() => setEditing(watch)} onChanged={() => void load()} />
        ))}
      </div>

      {editing && <EditSheet watch={editing === "new" ? null : editing} onClose={() => setEditing(null)} onSaved={() => void load()} />}
      {watching && <CameraSheet watch={watching} onClose={() => setCamera(null)} onChanged={() => void load()} />}
    </Stack>
  );
}
