import { useCallback, useEffect, useRef, useState } from "react";
import { Badge, Button, Card, Input, Stack, Text, Title } from "../design/components";
import { Icon } from "../design/icons";
import { Sheet } from "../design/Sheet";
import { haptic } from "../lib/haptics";
import type { PeerView } from "../lib/mesh";
import { useMesh, useTick } from "../lib/useMesh";
import { watches, type Assessment, type LadderStep, type Watch, type WatchStatus, type WatchSummary, type WatchView } from "../lib/watches";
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

/** Phone-shaped screens get a list and a full-screen camera; wide ones a grid. */
function useNarrow(): boolean {
  const query = "(max-width: 720px)";
  const [narrow, setNarrow] = useState(() => typeof window !== "undefined" && window.matchMedia(query).matches);
  useEffect(() => {
    const media = window.matchMedia(query);
    const update = () => setNarrow(media.matches);
    media.addEventListener("change", update);
    return () => media.removeEventListener("change", update);
  }, []);
  return narrow;
}

function outcomeTone(outcome: string): string {
  if (outcome === "ok") return "var(--success)";
  if (["flag", "watch", "unreadable"].includes(outcome)) return "var(--warning)";
  if (["alert", "breach", "failed"].includes(outcome)) return "var(--error)";
  return "var(--fg-faint)";
}

function ago(ts: number | null | undefined, now: number): string {
  if (!ts) return "no readings yet";
  const s = Math.max(0, Math.round((now - ts) / 1000));
  if (s < 60) return `${s} s ago`;
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  return `${Math.round(s / 3600)} h ago`;
}

function limits(w: { min: number | null; max: number | null }): string {
  return `${w.min ?? "–"} to ${w.max ?? "–"} °C`;
}

/** Recent values with the safe band shaded. */
function Sparkline({ series, min, max, small = false }: { series: [number, number][]; min: number | null; max: number | null; small?: boolean }) {
  if (series.length < 2) return small ? null : <div className="spark-empty t-small t-faint">The chart fills in as readings arrive.</div>;
  const values = series.map(([, v]) => v);
  const lo = Math.min(...values, min ?? Infinity) - 1;
  const hi = Math.max(...values, max ?? -Infinity) + 1;
  const [t0, t1] = [series[0][0], series[series.length - 1][0]];
  const W = 600, H = 120;
  const x = (t: number) => ((t - t0) / Math.max(1, t1 - t0)) * W;
  const y = (v: number) => H - ((v - lo) / Math.max(0.01, hi - lo)) * H;
  const path = series.map(([t, v], i) => `${i ? "L" : "M"}${x(t).toFixed(1)},${y(v).toFixed(1)}`).join(" ");
  const bandTop = y(max ?? hi);
  const bandBottom = y(min ?? lo);
  return (
    <svg className={small ? "spark spark-small" : "spark"} viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" role="img"
      aria-label={`Last ${series.length} readings, from ${values[0]} to ${values[values.length - 1]} °C`}>
      <rect x="0" y={bandTop} width={W} height={Math.max(0, bandBottom - bandTop)} className="spark-band" />
      <path d={path} className="spark-line" vectorEffect="non-scaling-stroke" />
      {!small && <circle cx={x(t1)} cy={y(values[values.length - 1])} r="4" className="spark-dot" />}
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

function statusOf(watch: WatchView): WatchStatus {
  return watch.latest ? watch.assessment?.status ?? "unknown" : "unknown";
}

function StatusBadges({ status, paused }: { status: WatchStatus; paused: boolean }) {
  return (
    <span className="row" style={{ gap: 6 }}>
      {paused ? <Badge tone="neutral">Paused</Badge> : <Badge tone={STATUS[status].tone}>{STATUS[status].label}</Badge>}
    </span>
  );
}

/** Value, chart, ladder and actions for one of this device's watches. */
function WatchBody({ watch, onCamera, onEdit, onChanged }: { watch: WatchView; onCamera: () => void; onEdit: () => void; onChanged: () => void }) {
  const now = useTick(true, 5000);
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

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
    <Stack gap="var(--space-3)">
      <div className="watch-now">
        <span className="watch-value">{watch.latest?.value != null ? `${watch.latest.value}` : "–"}<small> °C</small></span>
        <span className="t-small t-muted">
          {ago(watch.latest?.ts, now)}{watch.latest ? ` · ${watch.latest.source}${watch.latest.value == null ? " · unreadable" : ""}` : ""}
        </span>
      </div>
      <Sparkline series={watch.series} min={watch.min} max={watch.max} />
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
  );
}

/** A row in the phone layout; tapping it opens the detail. */
function WatchRow({ name, zone, device, value, status, paused, series, min, max, ts, onOpen, remoteOffline }: {
  name: string; zone: string; device: string; value: number | null | undefined; status: WatchStatus; paused: boolean;
  series: [number, number][]; min: number | null; max: number | null; ts: number | null | undefined; onOpen?: () => void; remoteOffline?: boolean;
}) {
  const now = useTick(true, 5000);
  const content = (
    <>
      <span className={`watch-dot dot-${paused ? "paused" : status}`} aria-hidden="true" />
      <span className="grow" style={{ minWidth: 0 }}>
        <span className="watch-row-name">{name}</span>
        <span className="t-small t-muted watch-row-sub">{zone ? `${zone} · ` : ""}{device}{paused ? " · paused" : ""}{remoteOffline ? " · offline" : ""} · {ago(ts, now)}</span>
      </span>
      <Sparkline series={series} min={min} max={max} small />
      <span className="watch-row-value">{value != null ? value : "–"}<small>°C</small></span>
    </>
  );
  return onOpen
    ? <button className="watch-row" onClick={onOpen} aria-label={`${name}, ${STATUS[status].label}${value != null ? `, ${value} °C` : ""}`}>{content}</button>
    : <div className="watch-row">{content}</div>;
}

/** A watch on a paired device: what it shares, view only. */
function RemoteCard({ watch, peer }: { watch: WatchSummary; peer: PeerView }) {
  const now = useTick(true, 5000);
  const status = watch.status ?? "unknown";
  return (
    <Card>
      <Stack gap="var(--space-3)">
        <div className="row wrap" style={{ justifyContent: "space-between", gap: "var(--space-2)" }}>
          <div>
            <Title>{watch.name}</Title>
            <Text size="small" muted>{watch.zone || "No zone"} · safe {limits(watch)}</Text>
          </div>
          <StatusBadges status={status} paused={!watch.enabled} />
        </div>
        <div className="watch-now">
          <span className="watch-value">{watch.value != null ? watch.value : "–"}<small> °C</small></span>
          <span className="t-small t-muted">{ago(watch.ts, now)}{watch.source ? ` · ${watch.source}` : ""}</span>
        </div>
        <Sparkline series={watch.series} min={watch.min} max={watch.max} />
        <Text size="small" muted>
          Watched by {peer.name}{peer.online ? "" : " (offline, last known)"}. Its alerts reach this device, and you can acknowledge them here.
        </Text>
      </Stack>
    </Card>
  );
}

/**
 * The camera, full screen, for propping a device in front of a display. The
 * stream starts once per watch: a refresh of the list must not restart it.
 */
function CameraView({ watch, onClose, onChanged }: { watch: WatchView; onClose: () => void; onChanged: () => void }) {
  const video = useRef<HTMLVideoElement>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [last, setLast] = useState<Assessment | null>(null);
  const [lastAt, setLastAt] = useState<number | null>(null);
  const [sending, setSending] = useState(false);
  const sendingRef = useRef(false);
  const now = useTick(true, 1000);
  // Latest props in a ref, so the stream's effect depends on nothing that changes per render.
  const latest = useRef({ watch, onChanged, onClose });
  latest.current = { watch, onChanged, onClose };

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
      const { assessment } = await watches.frame(latest.current.watch.id, blob);
      setLast(assessment);
      setLastAt(Date.now());
      setProblem(null);
      if (assessment.status === "alert") haptic("error");
      latest.current.onChanged();
    } catch (cause) {
      setProblem(cause instanceof Error ? cause.message : String(cause));
    } finally {
      sendingRef.current = false;
      setSending(false);
    }
  }, []);

  const stop = useCallback(() => {
    void watches.save({ ...latest.current.watch, enabled: false }).catch(() => {}).finally(() => {
      latest.current.onChanged();
      latest.current.onClose();
    });
  }, []);

  const watchId = watch.id;
  const interval = watch.interval_s;
  useEffect(() => {
    let stream: MediaStream | null = null;
    let lock: { release: () => Promise<void> } | null = null;
    let timer: number | undefined;
    let cancelled = false;
    (async () => {
      try {
        stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: "environment", width: { ideal: 1280 } }, audio: false });
        if (cancelled) {
          stream.getTracks().forEach((track) => track.stop());
          return;
        }
        if (video.current) {
          video.current.srcObject = stream;
          await video.current.play().catch(() => {});
        }
        // Keep the screen on while it watches.
        lock = await (navigator as unknown as { wakeLock?: { request: (type: string) => Promise<{ release: () => Promise<void> }> } }).wakeLock?.request("screen").catch(() => null) ?? null;
        // Watching again: a feed that then stops is worth an alert.
        const current = latest.current.watch;
        if (!current.enabled) void watches.save({ ...current, enabled: true }).catch(() => {});
        window.setTimeout(() => void capture(), 1500);
        timer = window.setInterval(() => void capture(), Math.max(5, interval) * 1000);
      } catch (cause) {
        const name = cause instanceof Error ? cause.name : "";
        setProblem(name === "NotAllowedError" ? "Camera access was refused. Allow the camera for inferN in the system settings." : `No camera available: ${cause instanceof Error ? cause.message : String(cause)}`);
      }
    })();
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      stream?.getTracks().forEach((track) => track.stop());
      void lock?.release().catch(() => {});
    };
  }, [watchId, interval, capture]);

  // Escape stops watching on a desktop.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") stop(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [stop]);

  const status = last?.status ?? statusOf(watch);
  const shown = last?.value ?? watch.latest?.value ?? null;
  const sense = last?.steps.find((step) => step.level === 0);
  const top = last ? Math.max(...last.steps.map((s) => s.level)) : null;
  return (
    <div className={`kiosk kiosk-${status}`} role="dialog" aria-modal="true" aria-label={`Watching ${watch.name}`}>
      <video ref={video} className="kiosk-video" playsInline muted autoPlay aria-label="Camera view of the display" />
      <div className="kiosk-top">
        <div className="grow" style={{ minWidth: 0 }}>
          <div className="kiosk-title">{watch.name}</div>
          <div className="kiosk-sub">{watch.zone ? `${watch.zone} · ` : ""}safe {limits(watch)} · every {watch.interval_s} s</div>
        </div>
        <button className="kiosk-close" onClick={stop} aria-label="Stop watching"><Icon name="x" /></button>
      </div>
      <div className="kiosk-panel">
        <div className="row" style={{ justifyContent: "space-between", alignItems: "flex-end", gap: 12 }}>
          <div>
            <div className="kiosk-value">{shown != null ? shown : "–"}<small>°C</small></div>
            <div className="kiosk-sub">{lastAt ? `read ${ago(lastAt, now)}` : sending ? "reading…" : "waiting for the first frame"}{top != null ? ` · decided at level ${top}` : ""}</div>
          </div>
          <span className={`kiosk-status kiosk-status-${status}`}>{STATUS[status].label}</span>
        </div>
        {sense && <div className="kiosk-detail">{sense.detail}</div>}
        {problem && <div className="kiosk-problem" role="alert">{problem}</div>}
        <div className="row" style={{ gap: 8 }}>
          <Button variant="secondary" disabled={sending} onClick={() => void capture()}>{sending ? "Reading…" : "Read now"}</Button>
          <span className="grow" />
          <Button variant="ghost" onClick={stop}>Stop watching</Button>
        </div>
        <div className="kiosk-note">Frames are read on this device and never uploaded. Keep inferN open.</div>
      </div>
    </div>
  );
}

const PRODUCTS = ["pharma", "dairy", "meat", "produce", "frozen", "other"];

function EditSheet({ watch, onClose, onSaved }: { watch: Partial<Watch> | null; onClose: () => void; onSaved: () => void }) {
  const [draft, setDraft] = useState<Partial<Watch>>(watch ?? { name: "Vaccine fridge", zone: "Store room", product: "pharma", min: 2, max: 8, sustain_minutes: 10, interval_s: 30, workflow: "cold-chain-triage", enabled: true });
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const num = (text: string) => (text.trim() === "" ? null : Number(text.replace(",", ".")));
  const unit = draft.kind === "humidity" ? "%" : "°C";
  const source = draft.source ?? { kind: "camera" as const };
  // A Home Assistant entity is read from /api/states/<entity>, its "state" field.
  const [ha, setHaFields] = useState(() => {
    const m = source.kind === "http" ? source.url.match(/^(.*)\/api\/states\/([^/?#]+)$/) : null;
    return { base: m?.[1] ?? "", entity: m?.[2] ?? "", token: source.kind === "http" ? source.token ?? "" : "" };
  });
  const setHa = (change: Partial<typeof ha>) => {
    const next = { ...ha, ...change };
    setHaFields(next);
    setDraft({ ...draft, source: { kind: "http", url: `${next.base.trim().replace(/\/$/, "")}/api/states/${next.entity.trim()}`, path: "state", token: next.token || null } });
  };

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
      {draft.basis && (
        <div className="callout" style={{ display: "flex", flexDirection: "column", gap: 4 }}>
          <span className="t-small">Limits from <strong>{draft.basis.source_title}</strong>:</span>
          <span className="t-small limit-quote">“{draft.basis.quote}”</span>
          <span className="t-small t-faint">Check them against the document before you save. Alerts will quote it.</span>
        </div>
      )}
      <div className="row wrap" style={{ gap: "var(--space-2)" }}>
        <div className="field" style={{ width: 110 }}><label htmlFor="w-min">Lowest {unit}</label><Input id="w-min" inputMode="decimal" value={draft.min ?? ""} onChange={(e) => setDraft({ ...draft, min: num(e.target.value) })} /></div>
        <div className="field" style={{ width: 110 }}><label htmlFor="w-max">Highest {unit}</label><Input id="w-max" inputMode="decimal" value={draft.max ?? ""} onChange={(e) => setDraft({ ...draft, max: num(e.target.value) })} /></div>
        <div className="field" style={{ width: 150 }}><label htmlFor="w-sustain">Breach after (min)</label><Input id="w-sustain" inputMode="numeric" value={draft.sustain_minutes ?? 10} onChange={(e) => setDraft({ ...draft, sustain_minutes: Number(e.target.value.replace(/\D/g, "")) || 0 })} /></div>
        <div className="field" style={{ width: 150 }}><label htmlFor="w-interval">Read every (s)</label><Input id="w-interval" inputMode="numeric" value={draft.interval_s ?? 30} onChange={(e) => setDraft({ ...draft, interval_s: Number(e.target.value.replace(/\D/g, "")) || 30 })} /></div>
      </div>
      {(source.kind === "camera" || source.kind === "push" || source.kind === "http") && (
        <div className="field">
          <label htmlFor="w-source">Readings from</label>
          <select id="w-source" className="select" value={source.kind}
            onChange={(e) => setDraft({ ...draft, source: e.target.value === "http" ? { kind: "http", url: "", path: "state", token: null } : { kind: e.target.value as "camera" | "push" } })}>
            <option value="camera">A phone camera reading a display</option>
            <option value="push">A sensor that posts readings</option>
            <option value="http">Home Assistant</option>
          </select>
          {source.kind === "push" && <span className="t-small t-faint">POST {"{ value }"} to /watches/&lt;id&gt;/reading, or type readings in by hand.</span>}
        </div>
      )}
      {source.kind === "http" && (
        <div className="row wrap" style={{ gap: "var(--space-2)" }}>
          <div className="field grow"><label htmlFor="w-ha">Home Assistant address</label>
            <Input id="w-ha" placeholder="http://homeassistant.local:8123" value={ha.base} onChange={(e) => setHa({ base: e.target.value })} /></div>
          <div className="field grow"><label htmlFor="w-entity">Entity</label>
            <Input id="w-entity" placeholder="sensor.freezer_temperature" value={ha.entity} onChange={(e) => setHa({ entity: e.target.value })} /></div>
          <div className="field grow"><label htmlFor="w-token">Long-lived token</label>
            <Input id="w-token" type="password" value={ha.token} onChange={(e) => setHa({ token: e.target.value })} /></div>
        </div>
      )}
      {!draft.basis && draft.kind !== "humidity" && <div className="field">
        <label htmlFor="w-product">What it stores</label>
        <select id="w-product" className="select" value={draft.product ?? "pharma"} onChange={(e) => setDraft({ ...draft, product: e.target.value })}>
          {PRODUCTS.map((p) => <option key={p} value={p}>{p}</option>)}
        </select>
        <span className="t-small t-faint">On a breach, a stronger device runs the cold-chain triage workflow for this product against your procedures.</span>
      </div>}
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

export function WatchPanel({ draft, onDraftUsed }: { draft?: Partial<Watch> | null; onDraftUsed?: () => void } = {}) {
  const { snapshot } = useMesh();
  const narrow = useNarrow();
  const [list, setList] = useState<WatchView[] | null>(null);
  const [offline, setOffline] = useState(false);
  const [editing, setEditing] = useState<Partial<Watch> | null | "new">(null);
  const [camera, setCamera] = useState<string | null>(null);
  const [opened, setOpened] = useState<string | null>(null);

  // A limit picked in the library arrives as a draft to confirm.
  useEffect(() => {
    if (!draft) return;
    setEditing(draft);
    onDraftUsed?.();
  }, [draft, onDraftUsed]);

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
  const me = snapshot?.me.name ?? "this device";
  const remote = (snapshot?.peers ?? []).filter((peer) => (peer.watches ?? []).length > 0);
  const watching = list?.find((w) => w.id === camera) ?? null;
  const detail = list?.find((w) => w.id === opened) ?? null;
  const total = (list?.length ?? 0) + remote.reduce((sum, peer) => sum + (peer.watches?.length ?? 0), 0);
  // Paused watches are not alerting, whatever their last reading said.
  const alerting = (list ?? []).filter((w) => w.enabled && statusOf(w) === "alert").length + remote.reduce((sum, peer) => sum + (peer.watches ?? []).filter((w) => w.enabled && w.status === "alert").length, 0);

  return (
    <Stack gap="var(--space-5)">
      <div className="page-head">
        <Stack gap="var(--space-1)">
          <h1>Watch</h1>
          <span className="t-body t-muted keep">
            {total > 0
              ? `${total} watch${total === 1 ? "" : "es"} across ${1 + remote.length} device${remote.length ? "s" : ""}${alerting ? `, ${alerting} alerting` : ", all quiet"}.`
              : "A device keeps an eye on something and calls a person only when it matters."}
          </span>
        </Stack>
        <Button variant="primary" onClick={() => setEditing("new")}><Icon name="plus" small /> New watch</Button>
      </div>

      {list && total === 0 && (
        <Card>
          <Stack gap="var(--space-3)">
            <Title>How a watch decides</Title>
            <Ladder assessment={null} />
            <Text size="small" muted>Prop a phone in front of a fridge display, or send readings from a sensor. Most readings stop at the rules and cost nothing.</Text>
            <div><Button variant="primary" onClick={() => setEditing("new")}><Icon name="plus" small /> Watch a fridge</Button></div>
          </Stack>
        </Card>
      )}

      {list && list.length > 0 && (
        <section className="stack" style={{ gap: "var(--space-3)" }} aria-label={`Watched by ${me}`}>
          <span className="section-label">On this device · {me}</span>
          {narrow ? (
            <div className="watch-list">
              {list.map((w) => (
                <WatchRow key={w.id} name={w.name} zone={w.zone} device="this device" value={w.latest?.value} status={statusOf(w)} paused={!w.enabled}
                  series={w.series} min={w.min} max={w.max} ts={w.latest?.ts} onOpen={() => setOpened(w.id)} />
              ))}
            </div>
          ) : (
            <div className="watch-grid">
              {list.map((w) => (
                <Card key={w.id}>
                  <Stack gap="var(--space-3)">
                    <div className="row wrap" style={{ justifyContent: "space-between", gap: "var(--space-2)" }}>
                      <div>
                        <Title>{w.name}</Title>
                        <Text size="small" muted>{w.zone || "No zone"} · safe {limits(w)} · breach after {w.sustain_minutes} min</Text>
                      </div>
                      <StatusBadges status={statusOf(w)} paused={!w.enabled} />
                    </div>
                    <WatchBody watch={w} onCamera={() => setCamera(w.id)} onEdit={() => setEditing(w)} onChanged={() => void load()} />
                  </Stack>
                </Card>
              ))}
            </div>
          )}
        </section>
      )}

      {remote.map((peer) => (
        <section key={peer.node_id} className="stack" style={{ gap: "var(--space-3)" }} aria-label={`Watched by ${peer.name}`}>
          <span className="section-label">On {peer.name}{peer.online ? "" : " · offline"}</span>
          {narrow ? (
            <div className="watch-list">
              {(peer.watches ?? []).map((w) => (
                <WatchRow key={w.id} name={w.name} zone={w.zone} device={peer.name} value={w.value} status={w.status ?? "unknown"} paused={!w.enabled}
                  series={w.series} min={w.min} max={w.max} ts={w.ts} remoteOffline={!peer.online} />
              ))}
            </div>
          ) : (
            <div className="watch-grid">
              {(peer.watches ?? []).map((w) => <RemoteCard key={w.id} watch={w} peer={peer} />)}
            </div>
          )}
        </section>
      ))}

      {detail && !watching && (
        <Sheet title={detail.name} onClose={() => setOpened(null)}>
          <div className="row wrap" style={{ justifyContent: "space-between", gap: 8 }}>
            <Text size="small" muted>{detail.zone || "No zone"} · safe {limits(detail)} · breach after {detail.sustain_minutes} min</Text>
            <StatusBadges status={statusOf(detail)} paused={!detail.enabled} />
          </div>
          <WatchBody watch={detail} onCamera={() => setCamera(detail.id)} onEdit={() => { setOpened(null); setEditing(detail); }} onChanged={() => void load()} />
        </Sheet>
      )}
      {editing && <EditSheet watch={editing === "new" ? null : editing} onClose={() => setEditing(null)} onSaved={() => void load()} />}
      {watching && <CameraView watch={watching} onClose={() => setCamera(null)} onChanged={() => void load()} />}
    </Stack>
  );
}
