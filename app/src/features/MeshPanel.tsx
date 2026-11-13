import { useEffect, useState } from "react";
import { IS_ANDROID, mesh, requestBlePermissions, tauriCall, type Snapshot } from "../lib/mesh";
import { Badge, Button, Card, Input, Stack, Text, Title } from "../design/components";

export function MeshPanel() {
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [code, setCode] = useState("");
  const [pairingError, setPairingError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [manualAddr, setManualAddr] = useState("");
  const [manualCode, setManualCode] = useState("");
  const [bleFound, setBleFound] = useState<any[]>([]);
  const [bleStatus, setBleStatus] = useState<string | null>(null);

  async function refresh() {
    try {
      setSnapshot(await mesh.state());
    } catch {
      setSnapshot(null);
    }
  }

  useEffect(() => {
    refresh();
    const timer = setInterval(refresh, 5000);
    return () => clearInterval(timer);
  }, []);

  // Opening Mesh is the moment local-network access matters: discovery, pairing
  // and routing all use LAN sockets, which Android 17 blocks until granted.
  useEffect(() => {
    if (!IS_ANDROID) return;
    let cancelled = false;
    void requestBlePermissions().then((problem) => {
      if (!cancelled && problem) setBleStatus(problem);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  async function openPairing() {
    await mesh.pairingOpen();
    await refresh();
  }

  async function pairWith(nodeId: string) {
    const nearby = snapshot?.nearby.find((n) => n.node_id === nodeId);
    if (!nearby || !code.trim()) return;
    setBusy(true);
    setPairingError(null);
    try {
      await mesh.pair(nearby.addrs, code.trim());
      setCode("");
      await refresh();
    } catch (e) {
      setPairingError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function forget(nodeId: string) {
    await mesh.forget(nodeId);
    await refresh();
  }

  async function pairManual() {
    if (!manualAddr.trim() || !manualCode.trim()) return;
    setBusy(true);
    setPairingError(null);
    try {
      await mesh.pair([manualAddr.trim()], manualCode.trim());
      setManualCode("");
      await refresh();
    } catch (e) {
      setPairingError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function bleAdvertise() {
    setPairingError(null);
    setBleStatus("requesting Bluetooth permission…");
    const denied = await requestBlePermissions();
    if (denied) {
      setBleStatus(denied);
      return;
    }
    try {
      const snap = await mesh.state();
      const pairing = await mesh.pairingOpen();
      const payload = JSON.stringify({
        v: 1,
        node_id: snap.me.node_id,
        name: snap.me.name,
        addrs: snap.me.addrs,
        code: pairing.code,
      });
      const { error } = await tauriCall<string>("ble_advertise", { payload });
      if (error) {
        setBleStatus(error);
        return;
      }
      const addressWarning = snap.me.addrs.length
        ? ""
        : " — no Wi-Fi address on this phone, so the peer will need a USB tunnel";
      setBleStatus(`advertising ${snap.me.name} · code ${pairing.code}${addressWarning}`);
      await refresh();
    } catch (e) {
      setBleStatus(e instanceof Error ? e.message : String(e));
    }
  }

  async function bleStop() {
    const { error } = await tauriCall<string>("ble_stop");
    setBleStatus(error ?? "stopped");
  }

  async function bleScan() {
    setPairingError(null);
    setBleStatus("scanning…");
    const { value, error } = await tauriCall<{ devices: any[]; error?: string | null }>("ble_scan");
    if (error) {
      setBleStatus(error);
      return;
    }
    const found = value?.devices ?? [];
    setBleFound(found);
    setBleStatus(value?.error ?? (found.length ? `${found.length} device(s) nearby` : "no pairing devices found"));
  }

  async function pairBle(payload: any) {
    const addrs: string[] = payload.addrs ?? [];
    const code: string = payload.code ?? "";
    if (!code) {
      setPairingError("That device did not send a pairing code. Try advertising again.");
      return;
    }
    // When the phone is cabled over USB, `adb forward tcp:7788 tcp:7777` gives a
    // path that works even if the access point isolates clients. Try it first:
    // an absent tunnel refuses instantly, while a dead LAN address waits for a
    // timeout.
    const candidates = ["127.0.0.1:7788", ...addrs];
    setBusy(true);
    setPairingError(null);
    try {
      await mesh.pair(candidates, code);
      setBleFound((current) => current.filter((p) => p.node_id !== payload.node_id));
      await refresh();
    } catch (e) {
      const detail = e instanceof Error ? e.message : String(e);
      setPairingError(
        addrs.length
          ? detail
          : `${detail}. The device advertised no network address; connect it over USB and run "adb forward tcp:7788 tcp:7777".`,
      );
    } finally {
      setBusy(false);
    }
  }

  if (!snapshot) {
    return (
      <Stack gap="var(--space-5)">
        <h1 style={{ fontSize: 22 }}>Mesh</h1>
        <Card><Text muted>The mesh is not reachable. Start the Aetherion cell first.</Text></Card>
      </Stack>
    );
  }

  const { me, nearby, peers, events } = snapshot;
  const unpaired = nearby.filter((n) => !n.trusted);

  return (
    <Stack gap="var(--space-5)">
      <Stack gap="var(--space-2)">
        <h1 style={{ fontSize: 22 }}>Mesh</h1>
        <Text muted>
          Devices discover each other on the local network and share inference after pairing.
        </Text>
      </Stack>

      <Card>
        <Stack gap="var(--space-3)">
          <div className="row" style={{ justifyContent: "space-between" }}>
            <Title>This device</Title>
            <Badge tone="success">{me.name}</Badge>
          </div>
          <Text size="small" mono muted>{me.node_id}</Text>
          <div className="row wrap" style={{ gap: "var(--space-2)" }}>
            <Badge tone="neutral">discovery: {me.discovery}</Badge>
            {me.providers.filter((p) => p.ready).map((p) => (
              <Badge key={p.id} tone={p.locality === "cloud" ? "warning" : "success"}>
                {p.label} · {p.models[0] ?? "local"}
              </Badge>
            ))}
            {me.providers.filter((p) => !p.ready).map((p) => (
              <Badge key={p.id} tone="error">{p.label} unavailable</Badge>
            ))}
          </div>
        </Stack>
      </Card>

      <Card>
        <Stack gap="var(--space-3)">
          <div className="row" style={{ justifyContent: "space-between" }}>
            <Title>Pairing</Title>
            {me.pairing ? (
              <Badge tone="info">code active</Badge>
            ) : (
              <Button variant="primary" onClick={openPairing}>Start pairing</Button>
            )}
          </div>
          {me.pairing && (
            <Stack gap="var(--space-2)">
              <Text>Show this code on the other device:</Text>
              <div className="row" style={{ gap: "var(--space-2)" }}>
                <span className="mono" style={{ fontSize: 28, letterSpacing: "0.2em" }}>{me.pairing.code}</span>
                <Badge tone="neutral">expires {me.pairing.expires_in_s}s</Badge>
              </div>
              <Button variant="secondary" onClick={() => { void mesh.pairingClose(); void refresh(); }}>
                Close
              </Button>
            </Stack>
          )}
          <Text size="small" muted>
            To pair with a nearby device, enter the code that device is showing.
          </Text>
        </Stack>
      </Card>

      <Card>
        <Stack gap="var(--space-3)">
          <Title>BLE proximity</Title>
          <Text size="small" muted>
            Pair by being nearby — no code to type. On the phone, advertise; on the desktop, scan.
          </Text>
          <div className="row wrap" style={{ gap: "var(--space-2)" }}>
            {IS_ANDROID ? (
              <>
                <Button variant="primary" onClick={() => void bleAdvertise()}>
                  Advertise over BLE
                </Button>
                <Button variant="secondary" onClick={() => void bleStop()}>
                  Stop
                </Button>
              </>
            ) : (
              <Button variant="primary" onClick={() => void bleScan()}>
                Scan BLE
              </Button>
            )}
            {bleStatus && <Badge tone="neutral">{bleStatus}</Badge>}
          </div>
          {bleFound.map((p, i) => (
            <div key={i} className="panel-item">
              <Stack gap="0" className="grow">
                <Text>{p.name ?? "device"}</Text>
                <Text size="small" muted>{(p.addrs ?? []).join(", ")}</Text>
              </Stack>
              <Button variant="secondary" disabled={busy} onClick={() => void pairBle(p)}>
                Pair
              </Button>
            </div>
          ))}
        </Stack>
      </Card>

      <Card>
        <Stack gap="var(--space-3)">
          <Title>Pair by address</Title>
          <Text size="small" muted>
            If a device is not discovered automatically, enter its address and the code it is showing. Over USB use
            <code> 127.0.0.1:7788 </code> with the matching <code>adb forward</code>/<code>adb reverse</code>.
          </Text>
          <div className="row wrap" style={{ gap: "var(--space-2)" }}>
            <Input
              placeholder="192.168.1.8:7777"
              value={manualAddr}
              onChange={(e) => setManualAddr(e.target.value)}
            />
            <Input
              placeholder="code"
              value={manualCode}
              onChange={(e) => setManualCode(e.target.value)}
              style={{ width: 100 }}
            />
            <Button
              variant="secondary"
              disabled={!manualAddr.trim() || !manualCode.trim() || busy}
              onClick={() => void pairManual()}
            >
              Pair
            </Button>
          </div>
          {pairingError && <Text size="small" muted>{pairingError}</Text>}
        </Stack>
      </Card>

      <Card>
        <Stack gap="var(--space-3)">
          <Title>Nearby ({nearby.length})</Title>
          {nearby.length === 0 && <Text muted>No devices discovered yet.</Text>}
          {nearby.map((n) => (
            <div key={n.node_id} className="panel-item">
              <Stack gap="0" className="grow">
                <Text>{n.name}</Text>
                <Text size="small" muted>
                  {n.platform} · {n.verified ? "identity verified" : "unverified"}
                  {n.trusted ? " · paired" : ""}
                </Text>
              </Stack>
              {!n.trusted && (
                <div className="row" style={{ gap: "var(--space-2)" }}>
                  <Input
                    placeholder="code"
                    value={n.verified ? code : ""}
                    disabled={!n.verified}
                    onChange={(e) => setCode(e.target.value)}
                    style={{ width: 90 }}
                  />
                  <Button
                    variant="secondary"
                    disabled={!n.verified || !code.trim() || busy}
                    onClick={() => void pairWith(n.node_id)}
                  >
                    Pair
                  </Button>
                </div>
              )}
            </div>
          ))}
          {pairingError && <Text size="small" muted>{pairingError}</Text>}
        </Stack>
      </Card>

      <Card>
        <Stack gap="var(--space-3)">
          <Title>Paired ({peers.length})</Title>
          {peers.length === 0 && <Text muted>No paired devices.</Text>}
          {peers.map((p) => (
            <div key={p.node_id} className="panel-item">
              <Stack gap="0" className="grow">
                <div className="row" style={{ gap: "var(--space-2)" }}>
                  <Text>{p.name}</Text>
                  <Badge tone={p.online ? "success" : "neutral"}>{p.online ? "online" : "offline"}</Badge>
                </div>
                {p.online && (
                  <div className="row wrap" style={{ gap: "var(--space-1)" }}>
                    {p.providers.map((prov) => (
                      <Badge key={prov.id} tone={prov.locality === "cloud" ? "warning" : "info"}>
                        {prov.label}
                      </Badge>
                    ))}
                  </div>
                )}
              </Stack>
              <Button variant="ghost" onClick={() => void forget(p.node_id)}>Forget</Button>
            </div>
          ))}
        </Stack>
      </Card>

      <Card>
        <Stack gap="var(--space-3)">
          <Title>Activity</Title>
          {events.length === 0 && <Text muted>No events.</Text>}
          {events.slice(0, 12).map((e, i) => (
            <div key={i} className="row" style={{ gap: "var(--space-2)" }}>
              <Badge tone="neutral">{e.kind}</Badge>
              <Text size="small" muted>{e.message}</Text>
            </div>
          ))}
        </Stack>
      </Card>
    </Stack>
  );
}
