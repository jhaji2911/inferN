import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  HAS_TAURI,
  IS_ANDROID,
  mesh,
  requestBlePermissions,
  tauriCall,
  type NearbyView,
  type PeerView,
  type ProviderInfo,
  type Snapshot,
} from "../lib/mesh";
import { useMesh, useTick } from "../lib/useMesh";
import { timeAgo } from "../lib/knowledge";
import { Badge, Button, Card, Input, Stack, Text, Title } from "../design/components";
import { Icon } from "../design/icons";
import { Sheet } from "../design/Sheet";
import { haptic } from "../lib/haptics";
import { ServerOffline } from "./ServerControl";
import { hotspot as phoneHotspot, wifi, type Hotspot } from "../lib/hotspot";

interface BleDevice {
  node_id?: string;
  name?: string;
  addrs?: string[];
  code?: string;
  /** The phone's offline hotspot, when it runs one. */
  hotspot?: { ssid: string; passphrase: string; security?: string };
}

/** What the radar shows: one entry per device, whichever way it was found. */
interface Entry {
  key: string;
  name: string;
  platform?: string;
  state: "online" | "offline" | "nearby";
  detail: string;
  peer?: PeerView;
  nearby?: NearbyView;
  ble?: BleDevice;
}

type Phase = "idle" | "requesting" | "code" | "pairing" | "done";
type FeedFilter = "all" | "devices" | "inference" | "library";

const PAIRING_WINDOW_S = 120;
const BLE_SCAN_EVERY_MS = 14_000;
const FEED_KINDS: Record<FeedFilter, string[] | null> = {
  all: null,
  devices: ["peer", "paired", "pairing", "nearby", "started", "warning"],
  inference: ["served", "workflow"],
  library: ["knowledge"],
};
const EVENT_TONE: Record<string, "success" | "info" | "warning" | "neutral"> = {
  paired: "success", peer: "info", served: "success", knowledge: "info", warning: "warning", workflow: "info", pairing: "info",
};

function isPhone(name: string, platform?: string): boolean {
  return /android|ios|phone|pixel|iphone/i.test(`${platform ?? ""} ${name}`);
}

/** Turn a transport error into something an operator can act on. */
function offlineReason(error?: string | null): string {
  if (!error) return "Not reachable yet.";
  if (/refused/i.test(error)) return "Found on the network, but the app is not running there.";
  if (/timed? ?out|unreachable|no route|network is down/i.test(error)) return "Not reachable on this network. Check that both devices are on the same Wi-Fi.";
  if (/authentication|unknown peer|forbidden/i.test(error)) return "It no longer recognises this device. Unpair and pair again.";
  if (/no known address/i.test(error)) return "No known address yet. It will appear once discovered.";
  return "Not reachable right now.";
}

function ProviderBadges({ providers }: { providers: ProviderInfo[] }) {
  return (
    <div className="row wrap" style={{ gap: 6 }}>
      {providers.map((provider) => (
        <Badge key={provider.id} tone={!provider.ready ? "neutral" : provider.locality === "cloud" ? "warning" : "success"}>
          <span title={provider.ready ? [provider.models.join(", "), ...provider.constraints].join(" · ") : provider.detail}>
            {provider.label.replace(/\s*\(.*\)$/, "")}
            {provider.ready ? (provider.models[0] ? ` · ${provider.models[0]}` : "") : " · not ready"}
            {provider.locality === "cloud" ? " · cloud" : ""}
            {provider.features?.includes("structured") ? " · format check passed" : ""}
          </span>
        </Badge>
      ))}
      {providers.length === 0 && <Text size="small" muted>no models shared</Text>}
    </div>
  );
}

/** You in the middle, other devices around you. Tap one to connect or use it. */
function Radar({ snapshot, entries, onPick }: { snapshot: Snapshot; entries: Entry[]; onPick: (entry: Entry) => void }) {
  const count = entries.length;
  const placed = entries.map((entry, index) => {
    // Spread evenly; a lone device sits upper left so it never hides the centre.
    const angle = ((count === 1 ? -140 : -90 + (360 * index) / count) * Math.PI) / 180;
    return { entry, x: 50 + Math.cos(angle) * 37, y: 50 + Math.sin(angle) * 35 };
  });
  return (
    <div className="radar" role="group" aria-label="Devices around you">
      <span className="radar-ring" /><span className="radar-ring" /><span className="radar-ring" />
      {count === 0 && <span className="radar-sweep" />}
      <svg className="radar-links" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
        {placed.map(({ entry, x, y }) => entry.state !== "offline" || entry.peer
          ? <line key={entry.key} className={entry.state} x1="50" y1="50" x2={x} y2={y} />
          : null)}
      </svg>
      <div className="radar-node me" style={{ left: "50%", top: "50%" }}>
        <span className="bubble"><Icon name={isPhone(snapshot.me.name, snapshot.me.platform) ? "phone" : "desktop"} /></span>
        <span className="tag"><span className="name">{snapshot.me.name}</span><span className="state">this device</span></span>
      </div>
      {placed.map(({ entry, x, y }) => (
        <button key={entry.key} className={`radar-node ${entry.state}`} style={{ left: `${x}%`, top: `${y}%` }}
          aria-label={`${entry.name}. ${entry.detail}`} onClick={() => { haptic("tick"); onPick(entry); }}>
          <span className="bubble"><Icon name={isPhone(entry.name, entry.platform) ? "phone" : "desktop"} /></span>
          <span className="tag"><span className="name">{entry.name}</span><span className="state">{entry.detail}</span></span>
        </button>
      ))}
      {count === 0 && (
        <div className="stack" style={{ position: "absolute", left: 0, right: 0, bottom: 4, alignItems: "center", textAlign: "center", zIndex: 2 }}>
          <Text size="small" muted>Looking for devices on this network. Open inferN on your other device.</Text>
        </div>
      )}
    </div>
  );
}

function CodeInput({ onComplete, disabled, label }: { onComplete: (code: string) => void; disabled: boolean; label: string }) {
  const [code, setCode] = useState("");
  return (
    <input className="input codebox" inputMode="numeric" autoComplete="one-time-code" maxLength={6} placeholder="······"
      value={code} disabled={disabled} aria-label={label}
      onChange={(event) => {
        const next = event.target.value.replace(/\D/g, "").slice(0, 6);
        setCode(next);
        if (next.length === 6) onComplete(next);
      }} />
  );
}

function DeviceSheet({
  entry, snapshot, onClose, onChanged, onAskOn, connectBle, rejoin,
}: {
  entry: Entry;
  snapshot: Snapshot;
  onClose: () => void;
  onChanged: () => Promise<void>;
  onAskOn: (nodeId: string) => void;
  connectBle: (device: BleDevice) => Promise<void>;
  rejoin: (nodeId: string, device: BleDevice) => Promise<boolean>;
}) {
  const [phase, setPhase] = useState<Phase>("idle");
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const peer = snapshot.peers.find((p) => p.node_id === (entry.peer?.node_id ?? entry.nearby?.node_id ?? entry.ble?.node_id)) ?? entry.peer;
  const addrs = entry.nearby?.addrs ?? entry.ble?.addrs ?? [];

  async function ask() {
    setPhase("requesting");
    setError(null);
    try {
      await mesh.requestPairing(addrs);
      setPhase("code");
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
      setPhase("idle");
    }
  }

  async function submit(code: string) {
    setPhase("pairing");
    setError(null);
    try {
      await mesh.pair(addrs, code);
      await onChanged();
      haptic("success");
      setPhase("done");
    } catch (cause) {
      const detail = cause instanceof Error ? cause.message : String(cause);
      haptic("error");
      setError(/rejected|wrong code/i.test(detail) ? "That code was not accepted. Check the code on the other device and try again." : detail);
      setPhase("code");
    }
  }

  if (phase === "done") {
    return (
      <Sheet title="Connected" onClose={onClose}>
        <span className="success-mark"><Icon name="check" /></span>
        <Text>You are now connected to {entry.name}. Its models and the shared library are available here, and yours there.</Text>
        <div className="row wrap" style={{ gap: "var(--space-2)" }}>
          {peer && <Button variant="primary" onClick={() => { onAskOn(peer.node_id); onClose(); }}><Icon name="chat" small /> Ask on {entry.name}</Button>}
          <Button variant="ghost" onClick={onClose}>Done</Button>
        </div>
      </Sheet>
    );
  }

  // ---- already connected
  if (peer) {
    return (
      <Sheet title={peer.name} onClose={onClose}>
        <div className="row-title">
          <span className={`avatar ${peer.online ? "online" : ""}`}><Icon name={isPhone(peer.name) ? "phone" : "desktop"} /></span>
          <Badge tone={peer.online ? "success" : "neutral"}>{peer.online ? "connected" : "offline"}</Badge>
          {peer.online && peer.rtt_ms != null && <Badge tone="neutral">{peer.rtt_ms} ms</Badge>}
        </div>
        {peer.online ? (
          <div className="kv">
            <span>Models</span><ProviderBadges providers={peer.providers} />
            <span>Library</span><span>{peer.knowledge_synced == null ? "checking…" : peer.knowledge_synced ? "In sync with this device" : "Syncing…"}</span>
            <span>Text reading</span><span>{peer.ocr ?? "not available"}</span>
            <span>Photo vision</span><span>{peer.vision ?? "not available"}</span>
            <span>Analysis</span>
            <span>
              {peer.providers.some((p) => p.ready && p.features?.includes("structured"))
                ? "Can run document analysis and workflows."
                : peer.providers.some((p) => p.ready)
                  ? `Not verified for analysis${peer.providers.flatMap((p) => p.constraints).find((c) => c.startsWith("failed")) ? `: ${peer.providers.flatMap((p) => p.constraints).find((c) => c.startsWith("failed"))}` : ". It hasn't passed the format check yet."}`
                  : "No model ready."}
            </span>
            <span>Address</span><span className="t-mono">{peer.addrs.slice(0, 2).join(", ")}</span>
            <span>Paired</span><span>{timeAgo(peer.paired_at)}</span>
          </div>
        ) : entry.ble?.hotspot ? (
          <Stack gap="var(--space-2)">
            <Text muted>{peer.name} is running an offline hotspot, <strong>{entry.ble.hotspot.ssid}</strong>. Join it to reconnect without any router or internet.</Text>
            <Text size="small" muted>This Mac's Wi-Fi moves onto it, so it has no internet until you leave the hotspot.</Text>
            {error && <div className="callout callout-error" role="alert">{error}</div>}
            <div><Button variant="primary" disabled={phase === "pairing"}
              onClick={() => {
                setPhase("pairing");
                setError(null);
                rejoin(peer.node_id, entry.ble!)
                  .then((online) => { setPhase("idle"); if (!online) setError(`Joined the hotspot, but ${peer.name} did not answer yet. It will reconnect on its own once it does.`); })
                  .catch((cause) => { setError(cause instanceof Error ? cause.message : String(cause)); setPhase("idle"); });
              }}>
              <Icon name="mesh" small /> {phase === "pairing" ? "Joining…" : "Join hotspot and reconnect"}
            </Button></div>
          </Stack>
        ) : (
          <Text muted>{offlineReason(peer.last_error)}</Text>
        )}
        {peer.failures > 0 && <Text size="small" muted>{peer.failures} recent failed request{peer.failures === 1 ? "" : "s"}.</Text>}
        <div className="row wrap" style={{ gap: "var(--space-2)" }}>
          {peer.online && <Button variant="primary" onClick={() => { onAskOn(peer.node_id); onClose(); }}><Icon name="chat" small /> Ask on {peer.name}</Button>}
          {confirming
            ? <><Button variant="danger" onClick={() => void mesh.forget(peer.node_id).then(onChanged).then(onClose)}>Unpair</Button><Button variant="ghost" onClick={() => setConfirming(false)}>Cancel</Button></>
            : <Button variant="ghost" onClick={() => setConfirming(true)}><Icon name="trash" small /> Unpair</Button>}
        </div>
      </Sheet>
    );
  }

  // ---- found over Bluetooth: the code came with it, one tap
  if (entry.ble) {
    return (
      <Sheet title={`Connect to ${entry.name}`} onClose={onClose}>
        <Text muted>{entry.name} is advertising over Bluetooth, so there is nothing to type.</Text>
        {entry.ble.hotspot && (
          <Text size="small" muted>
            It runs an offline hotspot, <strong>{entry.ble.hotspot.ssid}</strong>. Connecting moves this Mac's Wi-Fi onto it, so there is no internet until you leave it.
          </Text>
        )}
        {error && <div className="callout callout-error" role="alert">{error}</div>}
        <div className="row" style={{ gap: "var(--space-2)" }}>
          <Button variant="primary" disabled={phase === "pairing"}
            onClick={() => { setPhase("pairing"); connectBle(entry.ble!).then(() => setPhase("done")).catch((cause) => { setError(cause instanceof Error ? cause.message : String(cause)); setPhase("idle"); }); }}>
            {phase === "pairing" ? "Connecting…" : "Connect"}
          </Button>
          <Button variant="ghost" onClick={onClose}>Cancel</Button>
        </div>
      </Sheet>
    );
  }

  // ---- found on the network: ask it to show a code, type the code here
  const nearby = entry.nearby;
  return (
    <Sheet title={`Connect to ${entry.name}`} onClose={onClose}>
      <div className="row-title">
        <span className="avatar"><Icon name={isPhone(entry.name, entry.platform) ? "phone" : "desktop"} /></span>
        {nearby && <Badge tone={nearby.verified ? "success" : "error"}>{nearby.verified ? "identity verified" : "unverified"}</Badge>}
      </div>
      {phase === "idle" || phase === "requesting" ? (
        <>
          <Text muted>{entry.name} will show a six-digit code on its screen. Type it here to connect.</Text>
          {error && <div className="callout callout-error" role="alert">{error}</div>}
          <div className="row wrap" style={{ gap: "var(--space-2)" }}>
            <Button variant="primary" disabled={phase === "requesting" || !nearby?.verified} onClick={() => void ask()}>
              {phase === "requesting" ? "Asking…" : `Ask ${entry.name} for a code`}
            </Button>
            <Button variant="ghost" onClick={() => setPhase("code")}>I already have a code</Button>
          </div>
        </>
      ) : (
        <>
          <Text muted>Enter the code shown on {entry.name}.</Text>
          <CodeInput onComplete={(code) => void submit(code)} disabled={phase === "pairing"} label={`Pairing code shown on ${entry.name}`} />
          {error && <div className="callout callout-error" role="alert">{error}</div>}
          <div className="row" style={{ justifyContent: "space-between" }}>
            <Text size="small" muted>{phase === "pairing" ? "Connecting…" : "The code works once and expires in two minutes."}</Text>
            <Button variant="ghost" onClick={() => void ask()}>Show it again</Button>
          </div>
        </>
      )}
    </Sheet>
  );
}

export function MeshPanel({ onAskOn }: { onAskOn: (nodeId: string) => void }) {
  const { snapshot, live, refresh } = useMesh();
  const [picked, setPicked] = useState<string | null>(null);
  const [bleFound, setBleFound] = useState<BleDevice[]>([]);
  const [bleStatus, setBleStatus] = useState<string | null>(null);
  const [bleAvailable, setBleAvailable] = useState(!IS_ANDROID && HAS_TAURI);
  const [advertising, setAdvertising] = useState(false);
  // Phone: its offline hotspot. Desktop: the hotspot this app joined.
  const [ownHotspot, setOwnHotspot] = useState<Hotspot | null>(null);
  const [joined, setJoined] = useState<string | null>(null);
  const [showPass, setShowPass] = useState(false);
  const [pairingError, setPairingError] = useState<string | null>(null);
  const [manualAddr, setManualAddr] = useState("");
  const [manualCode, setManualCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [feed, setFeed] = useState<FeedFilter>("all");
  const pairing = snapshot?.me.pairing;
  const now = useTick(Boolean(pairing));
  const [seenAt, setSeenAt] = useState(Date.now());
  const scanning = useRef(false);

  useEffect(() => setSeenAt(Date.now()), [pairing?.expires_in_s, pairing?.code]);
  const remaining = pairing ? Math.max(0, pairing.expires_in_s - Math.floor((now - seenAt) / 1000)) : 0;

  // Discovery, pairing and routing use LAN sockets, which recent Android
  // versions block until the nearby-devices permission is granted.
  useEffect(() => {
    if (!IS_ANDROID || !HAS_TAURI) return;
    void requestBlePermissions().then((problem) => problem && setBleStatus(problem));
  }, []);

  useEffect(() => {
    if (!HAS_TAURI) return;
    if (IS_ANDROID) void phoneHotspot.status().then((h) => setOwnHotspot(h?.status === "on" ? h : null)).catch(() => {});
    else void wifi.joined().then((ssid) => setJoined(ssid ?? null)).catch(() => {});
  }, []);

  // The desktop looks for phones advertising over Bluetooth while this screen is open.
  const scan = useCallback(async () => {
    if (scanning.current) return;
    scanning.current = true;
    const { value, error } = await tauriCall<{ devices: BleDevice[]; error?: string | null }>("ble_scan");
    scanning.current = false;
    if (error || value?.error) {
      // Outside the desktop app, or Bluetooth is off or not allowed: stop trying.
      setBleStatus(error ?? value?.error ?? null);
      setBleAvailable(false);
      return;
    }
    setBleFound(value?.devices ?? []);
  }, []);

  useEffect(() => {
    if (IS_ANDROID || !bleAvailable) return;
    void scan();
    const timer = setInterval(() => document.visibilityState === "visible" && void scan(), BLE_SCAN_EVERY_MS);
    return () => clearInterval(timer);
  }, [scan, bleAvailable]);

  const entries = useMemo<Entry[]>(() => {
    if (!snapshot) return [];
    const out: Entry[] = snapshot.peers.map((peer) => {
      const ble = bleFound.find((device) => device.node_id === peer.node_id);
      return {
        key: peer.node_id, name: peer.name, state: peer.online ? "online" : "offline", peer, ble,
        detail: peer.online
          ? `Connected${peer.rtt_ms != null ? ` · ${peer.rtt_ms} ms` : ""}`
          : ble?.hotspot ? "Offline hotspot nearby · tap to join" : "Offline",
      };
    });
    const known = new Set(out.map((entry) => entry.key));
    for (const node of snapshot.nearby.filter((n) => !n.trusted && !known.has(n.node_id))) {
      const ble = bleFound.find((device) => device.node_id === node.node_id);
      out.push({ key: node.node_id, name: node.name, platform: node.platform, state: "nearby", nearby: node, ble, detail: "Tap to connect" });
      known.add(node.node_id);
    }
    for (const device of bleFound.filter((d) => d.node_id && !known.has(d.node_id))) {
      out.push({ key: device.node_id!, name: device.name ?? "Device", state: "nearby", ble: device, detail: device.hotspot ? "Offline hotspot · tap to connect" : "Tap to connect" });
    }
    return out;
  }, [snapshot, bleFound]);

  const selected = entries.find((entry) => entry.key === picked) ?? null;

  async function connectBle(device: BleDevice) {
    if (!device.code) throw new Error("That device did not send a pairing code. Ask it to advertise again.");
    const addrs = device.addrs ?? [];
    if (device.hotspot) await joinHotspot(device);
    // The USB tunnel refuses instantly when absent; a dead LAN address would
    // wait for a timeout, so try the tunnel first.
    try {
      await mesh.pair(["127.0.0.1:7788", ...addrs], device.code);
    } catch (cause) {
      const detail = cause instanceof Error ? cause.message : String(cause);
      throw new Error(addrs.length ? detail : `${detail}. The device advertised no network address; connect it over USB and run "adb forward tcp:7788 tcp:7777".`);
    }
    setBleFound((current) => current.filter((entry) => entry.node_id !== device.node_id));
    await refresh();
  }

  /** Desktop: move this Mac onto the phone's hotspot (returns at once if already reachable). */
  async function joinHotspot(device: BleDevice) {
    if (!device.hotspot) return;
    await wifi.join(device.hotspot.ssid, device.hotspot.passphrase, device.addrs ?? []);
    setJoined(await wifi.joined().catch(() => null) ?? device.hotspot.ssid);
  }

  /** Desktop: reach an already-paired phone again through its hotspot. */
  async function rejoin(nodeId: string, device: BleDevice): Promise<boolean> {
    await joinHotspot(device);
    const { online } = await mesh.peerAddrs(nodeId, device.addrs ?? []);
    await refresh();
    return online;
  }

  async function leaveHotspot() {
    setBusy(true);
    try {
      await wifi.leave();
      setJoined(null);
    } catch (cause) {
      setBleStatus(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  /** Phone: start the offline hotspot, then advertise it with the pairing details. */
  async function startHotspot() {
    setBusy(true);
    setBleStatus("Starting the offline hotspot…");
    try {
      const denied = await requestBlePermissions();
      if (denied) return setBleStatus(denied);
      const before = new Set((await mesh.state()).me.addrs);
      const started = await phoneHotspot.start();
      setOwnHotspot(started);
      // The node lists the hotspot's address once Android brings it up.
      let fresh: string[] = [];
      for (let i = 0; i < 20 && fresh.length === 0; i++) {
        await new Promise((r) => setTimeout(r, 500));
        fresh = (await mesh.state()).me.addrs.filter((addr) => !before.has(addr));
      }
      await advertise(started, fresh);
    } catch (cause) {
      setBleStatus(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  async function stopHotspot() {
    setBusy(true);
    try {
      await tauriCall("ble_stop");
      await phoneHotspot.stop();
      await mesh.pairingClose().catch(() => {});
      setOwnHotspot(null);
      setAdvertising(false);
      setBleStatus(null);
      await refresh();
    } finally {
      setBusy(false);
    }
  }

  async function advertise(withHotspot: Hotspot | null = ownHotspot, first: string[] = []) {
    setBleStatus("Requesting Bluetooth permission…");
    const denied = await requestBlePermissions();
    if (denied) return setBleStatus(denied);
    try {
      const state = await mesh.state();
      const window = state.me.pairing ?? await mesh.pairingOpen();
      // Hotspot addresses first: they are the ones that work offline.
      const addrs = [...first, ...state.me.addrs.filter((addr) => !first.includes(addr))];
      const payload = JSON.stringify({
        v: withHotspot?.ssid ? 2 : 1, node_id: state.me.node_id, name: state.me.name, addrs, code: window.code,
        ...(withHotspot?.ssid ? { hotspot: { ssid: withHotspot.ssid, passphrase: withHotspot.passphrase ?? "", security: withHotspot.security } } : {}),
      });
      const { error } = await tauriCall<string>("ble_advertise", { payload });
      if (error) return setBleStatus(error);
      setAdvertising(true);
      setBleStatus(addrs.length ? null : "This phone has no Wi-Fi address; the desktop will need a USB tunnel.");
      await refresh();
    } catch (cause) {
      setBleStatus(cause instanceof Error ? cause.message : String(cause));
    }
  }

  async function stopAdvertising() {
    await tauriCall("ble_stop");
    await mesh.pairingClose();
    setAdvertising(false);
    await refresh();
  }

  async function pairManual() {
    setBusy(true);
    setPairingError(null);
    try {
      await mesh.pair([manualAddr.trim()], manualCode);
      setManualCode("");
      await refresh();
    } catch (cause) {
      setPairingError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }

  if (!snapshot) {
    return (
      <Stack gap="var(--space-4)">
        <div className="page-head"><h1>Devices</h1></div>
        {IS_ANDROID
          ? <><div className="callout callout-warning">This phone is still starting up.</div>
              <div><Button variant="secondary" onClick={() => void refresh()}>Retry</Button></div></>
          : <ServerOffline />}
      </Stack>
    );
  }

  const { me, events } = snapshot;
  const online = snapshot.peers.filter((peer) => peer.online);
  const models = me.providers.filter((p) => p.ready).length + online.reduce((sum, peer) => sum + peer.providers.filter((p) => p.ready).length, 0);
  const kinds = FEED_KINDS[feed];
  const shown = events.filter((event) => !kinds || kinds.includes(event.kind)).slice(0, 30);

  return (
    <Stack gap="var(--space-5)">
      <div className="page-head">
        <Stack gap="var(--space-1)">
          <h1>Devices</h1>
          <Text muted>Connect a device once. Then it can use your models and library, and you can use its.</Text>
        </Stack>
        <Badge tone={live ? "success" : "warning"}><span className={`live-dot ${live ? "" : "idle"}`} /> {live ? "live" : "reconnecting"}</Badge>
      </div>

      {joined && (
        <div className="callout callout-warning">
          <div className="analysis-bar">
            <span className="grow">This Mac is on <strong>{joined}</strong>, a phone's offline hotspot, so it has no internet over Wi-Fi.</span>
            <Button variant="secondary" disabled={busy} onClick={() => void leaveHotspot()}>Leave hotspot</Button>
          </div>
        </div>
      )}

      <div className="devices-layout">
      <Card>
        <Stack gap="var(--space-3)">
          <Radar snapshot={snapshot} entries={entries} onPick={(entry) => setPicked(entry.key)} />
          <div className="row wrap" style={{ justifyContent: "center", gap: "var(--space-2)" }}>
            <Badge tone="neutral">{online.length} of {snapshot.peers.length} connected</Badge>
            <Badge tone="neutral">{models} model{models === 1 ? "" : "s"} available</Badge>
            <Badge tone="neutral">{snapshot.knowledge?.sources ?? 0} shared sources</Badge>
            {me.ocr && <Badge tone="neutral">reads text: {me.ocr}</Badge>}
            {me.vision && <Badge tone="neutral">sees photos: {me.vision}</Badge>}
          </div>
        </Stack>
      </Card>


      <div className="grid-2">
        <Card>
          <Stack gap="var(--space-3)">
            <Title>Be found</Title>
            {pairing ? (
              <>
                <Text size="small" muted>Type this code on the other device. It works once.</Text>
                <span className="code-display" aria-label={`Pairing code ${pairing.code.split("").join(" ")}`}>{pairing.code}</span>
                <div className="progress" aria-hidden="true"><span style={{ width: `${(remaining / PAIRING_WINDOW_S) * 100}%` }} /></div>
                <div className="row wrap" style={{ gap: "var(--space-2)" }}>
                  <Text size="small" muted>{remaining}s left · {pairing.attempts_left} attempt{pairing.attempts_left === 1 ? "" : "s"}</Text>
                  <span className="grow" />
                  <Button variant="ghost" onClick={() => void (IS_ANDROID && advertising ? stopAdvertising() : mesh.pairingClose().then(refresh))}>Cancel</Button>
                </div>
              </>
            ) : (
              <>
                <Text size="small" muted>
                  Other devices on this network already see {me.name}. Show a code if they ask for one, or let phones find you over Bluetooth.
                </Text>
                <div className="row wrap" style={{ gap: "var(--space-2)" }}>
                  <Button variant="secondary" onClick={() => void mesh.pairingOpen().then(refresh)}>Show a code</Button>
                  {IS_ANDROID && HAS_TAURI && <Button variant="secondary" onClick={() => void advertise()}><Icon name="bluetooth" small /> Visible over Bluetooth</Button>}
                  {IS_ANDROID && HAS_TAURI && !ownHotspot && <Button variant="secondary" disabled={busy} onClick={() => void startHotspot()}><Icon name="mesh" small /> Start offline hotspot</Button>}
                </div>
              </>
            )}
            {ownHotspot && (
              <div className="callout callout-info">
                <Stack gap="var(--space-2)">
                  <Text size="small"><strong>Offline hotspot on.</strong> Nearby devices join <strong>{ownHotspot.ssid}</strong> to reach {me.name} with no router or internet. A paired Mac sees it over Bluetooth and joins with one tap.</Text>
                  <Text size="small" mono muted>
                    password {showPass ? ownHotspot.passphrase : "••••••••"}{" "}
                    <button className="chip" onClick={() => setShowPass((v) => !v)}>{showPass ? "hide" : "show"}</button>
                  </Text>
                  <div className="row wrap" style={{ gap: "var(--space-2)" }}>
                    {!advertising && <Button variant="secondary" onClick={() => void advertise()}><Icon name="bluetooth" small /> Advertise again</Button>}
                    <Button variant="ghost" disabled={busy} onClick={() => void stopHotspot()}>Stop hotspot</Button>
                  </div>
                </Stack>
              </div>
            )}
            {bleStatus && <Text size="small" muted>{bleStatus}</Text>}
          </Stack>
        </Card>

        <Card>
          <Stack gap="var(--space-3)">
            <Title>Can't see a device?</Title>
            {!IS_ANDROID && HAS_TAURI && (
              <div className="row wrap" style={{ gap: "var(--space-2)" }}>
                <Button variant="secondary" onClick={() => { setBleAvailable(true); void scan(); }}><Icon name="bluetooth" small /> Scan Bluetooth now</Button>
                <Text size="small" muted>Phones show up on the radar while they advertise.</Text>
              </div>
            )}
            <details>
              <summary className="t-small t-muted" style={{ cursor: "pointer" }}>Connect by address</summary>
              <Stack gap="var(--space-2)">
                <Text size="small" muted>
                  For networks that hide devices from each other. Over USB run <code>adb forward tcp:7788 tcp:7777</code> and use <code>127.0.0.1:7788</code>.
                </Text>
                <div className="row wrap" style={{ gap: "var(--space-2)" }}>
                  <div className="grow" style={{ minWidth: 150 }}>
                    <Input placeholder="192.168.1.8:7777" value={manualAddr} aria-label="Device address" onChange={(event) => setManualAddr(event.target.value)} />
                  </div>
                  <div style={{ width: 96 }}>
                    <Input placeholder="code" inputMode="numeric" maxLength={6} value={manualCode} aria-label="Pairing code"
                      onChange={(event) => setManualCode(event.target.value.replace(/\D/g, ""))} />
                  </div>
                  <Button variant="secondary" disabled={!manualAddr.trim() || manualCode.length < 6 || busy} onClick={() => void pairManual()}>Connect</Button>
                </div>
                {pairingError && <div className="callout callout-error" role="alert">{pairingError}</div>}
              </Stack>
            </details>
            <Text size="small" mono muted>{me.addrs.join("  ·  ") || "no network address"}</Text>
          </Stack>
        </Card>
      </div>
      </div>

      <Card>
        <Stack gap="var(--space-3)">
          <div className="row wrap" style={{ justifyContent: "space-between", gap: "var(--space-2)" }}>
            <Title>Activity</Title>
            <div className="row wrap" style={{ gap: 6 }}>
              {(Object.keys(FEED_KINDS) as FeedFilter[]).map((name) => (
                <button key={name} className={`chip ${feed === name ? "active" : ""}`} aria-pressed={feed === name} onClick={() => setFeed(name)}>
                  <span style={{ textTransform: "capitalize" }}>{name}</span>
                </button>
              ))}
            </div>
          </div>
          {shown.length === 0 && <Text muted>Nothing yet.</Text>}
          <div className="feed" aria-live="polite">
            {shown.map((event, index) => (
              <div key={`${event.ts}-${index}`} className="feed-item">
                <time dateTime={new Date(event.ts).toISOString()}>{new Date(event.ts).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" })}</time>
                <Badge tone={EVENT_TONE[event.kind] ?? "neutral"}>{event.kind}</Badge>
                <span>{event.message}</span>
              </div>
            ))}
          </div>
        </Stack>
      </Card>

      {selected && (
        <DeviceSheet key={selected.key} entry={selected} snapshot={snapshot} onClose={() => setPicked(null)}
          onChanged={refresh} onAskOn={onAskOn} connectBle={connectBle} rejoin={rejoin} />
      )}
    </Stack>
  );
}
